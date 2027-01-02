use mimop::state::SaveState;
use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::system::Stm32f411System;
use mimop_stm32f4::{
    bus::Stm32f411Bus,
    gpio::{PortId, reg as gpio},
    memory_map as m,
    tim::{Tim, TimId, reg as tim},
};
use proptest::prelude::*;

fn write(b: &mut Stm32f411Bus, offset: u32, value: u32) {
    b.write32(&(), m::TIM2_BASE + offset, value).unwrap();
}
fn read(b: &mut Stm32f411Bus, offset: u32) -> u32 {
    b.read32(&(), m::TIM2_BASE + offset).unwrap()
}
fn setup(mode: u32, ccer: u32, psc: u32) -> Stm32f411Bus {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1).unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::MODER, 2).unwrap();
    write(&mut b, tim::ARR, 1000);
    write(&mut b, tim::PSC, psc);
    write(&mut b, tim::EGR, 1);
    write(&mut b, tim::SR, 0);
    write(&mut b, tim::CCMR1, mode);
    write(&mut b, tim::CCER, ccer);
    write(&mut b, tim::CR1, 1);
    assert_eq!(b.take_unsupported(), None);
    b
}

#[test]
fn host_edges_capture_at_change_tick_and_ccr_read_clears_flag() {
    let mut b = setup(1, 1, 3);
    b.set_now(Tick(13));
    b.gpio_mut(PortId::A).set_external(0, Some(true));
    assert_eq!(read(&mut b, tim::SR) & 2, 2);
    assert_eq!(read(&mut b, tim::CCR1), 3);
    assert_eq!(read(&mut b, tim::SR) & 2, 0);
    b.set_now(Tick(21));
    b.gpio_mut(PortId::A).set_external(0, Some(false));
    assert_eq!(read(&mut b, tim::SR) & 2, 0);
}

#[test]
fn routing_a_high_pad_primes_capture_before_the_first_falling_edge() {
    for via_gpio_mut in [false, true] {
        let mut b = Stm32f411Bus::new(None);
        b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
        b.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
        write(&mut b, tim::ARR, 1000);
        write(&mut b, tim::CCMR1, 1);
        write(&mut b, tim::CCER, 0xb);
        write(&mut b, tim::CR1, 1);
        b.set_now(Tick(10));
        b.gpio_mut(PortId::A).set_external(0, Some(true));
        if via_gpio_mut {
            b.gpio_mut(PortId::A).write(gpio::AFRL, 1, !0);
            b.gpio_mut(PortId::A).write(gpio::MODER, 2, !0);
        } else {
            b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1).unwrap();
            b.write32(&(), m::GPIOA_BASE + gpio::MODER, 2).unwrap();
        }
        assert_eq!(read(&mut b, tim::SR) & 2, 0, "gpio_mut={via_gpio_mut}");
        b.set_now(Tick(15));
        b.gpio_mut(PortId::A).set_external(0, Some(false));
        assert_eq!(read(&mut b, tim::SR) & 2, 2, "gpio_mut={via_gpio_mut}");
        assert_eq!(read(&mut b, tim::CCR1), 15);
    }
}

#[test]
fn switching_capture_route_primes_the_new_timer_before_the_first_falling_edge() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x40, 1 | (1 << 3)).unwrap();
    for base in [m::TIM2_BASE, m::TIM5_BASE] {
        b.write32(&(), base + tim::ARR, 1000).unwrap();
        b.write32(&(), base + tim::CCMR1, 1).unwrap();
        b.write32(&(), base + tim::CCER, 0xb).unwrap();
        b.write32(&(), base + tim::CR1, 1).unwrap();
    }
    b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1).unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::MODER, 2).unwrap();
    b.set_now(Tick(10));
    b.gpio_mut(PortId::A).set_external(0, Some(true));
    b.set_now(Tick(12));
    b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 2).unwrap();
    assert_eq!(b.read32(&(), m::TIM5_BASE + tim::SR).unwrap() & 2, 0);
    b.set_now(Tick(15));
    b.gpio_mut(PortId::A).set_external(0, Some(false));
    assert_eq!(b.read32(&(), m::TIM5_BASE + tim::SR).unwrap() & 2, 2);
    assert_eq!(b.read32(&(), m::TIM5_BASE + tim::CCR1).unwrap(), 15);
}

#[test]
fn polarity_prescaler_overcapture_and_forced_capture() {
    for (ccer, edges) in [(1, 1), (3, 1), (0xb, 2)] {
        let mut b = setup(1 | (1 << 2), ccer, 0);
        for t in 1..=8 {
            b.set_now(Tick(t));
            b.gpio_mut(PortId::A).set_external(0, Some(t % 2 == 1));
        }
        assert_eq!(
            read(&mut b, tim::CCR1),
            if edges == 2 {
                8
            } else if ccer == 1 {
                7
            } else {
                8
            }
        );
        write(&mut b, tim::EGR, 2);
        assert_ne!(read(&mut b, tim::SR) & (1 << 9), 0);
    }
}

#[test]
fn every_input_prescaler_division_selects_its_nth_edge() {
    for shift in 0..4 {
        let mut b = setup(1 | (shift << 2), 1, 0);
        let selected = 1 << shift;
        for t in 1..=(selected * 2 - 1) {
            b.set_now(Tick(t as u64));
            b.gpio_mut(PortId::A).set_external(0, Some(t % 2 == 1));
            assert_eq!(read(&mut b, tim::SR) & 2 != 0, t == selected * 2 - 1);
        }
        assert_eq!(read(&mut b, tim::CCR1), (selected * 2 - 1) as u32);
    }
}

#[test]
fn unsupported_input_features_have_specific_reasons() {
    let mut t = Tim::new(TimId::Two);
    assert_eq!(t.write(tim::OR, 1 << 10, !0, Tick(0)), None);
    t.write(tim::CCMR1, 1, !0, Tick(0));
    assert_eq!(t.write(tim::CCER, 1, !0, Tick(0)), None);
    let mut t = Tim::new(TimId::Two);
    assert!(
        t.write(tim::SMCR, 0x14, !0, Tick(0))
            .unwrap()
            .contains("slave")
    );
    let mut t = Tim::new(TimId::Two);
    t.write(tim::CCMR1, 1, !0, Tick(0));
    assert!(
        t.write(tim::CCER, 9, !0, Tick(0))
            .unwrap()
            .contains("polarity")
    );
    let mut t = Tim::new(TimId::Eleven);
    t.write(tim::CCMR1, 2, !0, Tick(0));
    assert!(
        t.write(tim::CCER, 1, !0, Tick(0))
            .unwrap()
            .contains("neighbour")
    );
}

#[test]
fn indirect_ti2_mapping_prescale_reset_and_irq() {
    let mut b = setup(2 | (2 << 2), 1, 0);
    b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1 | (1 << 4))
        .unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::MODER, 2 | (2 << 2))
        .unwrap();
    write(&mut b, tim::DIER, 2);
    for t in 1..=6 {
        b.set_now(Tick(t));
        b.gpio_mut(PortId::A).set_external(1, Some(t % 2 == 1));
    }
    assert_eq!(read(&mut b, tim::SR) & 2, 0);
    b.set_now(Tick(7));
    b.gpio_mut(PortId::A).set_external(1, Some(true));
    assert_eq!(read(&mut b, tim::CCR1), 7);
    assert!(!b.tim_irq(28));
    write(&mut b, tim::CCER, 0);
    write(&mut b, tim::CCER, 1);
    for t in 8..=13 {
        b.set_now(Tick(t));
        b.gpio_mut(PortId::A).set_external(1, Some(t % 2 == 1));
    }
    assert_eq!(read(&mut b, tim::SR) & 2, 0);
    b.set_now(Tick(14));
    b.gpio_mut(PortId::A).set_external(1, Some(false));
    b.set_now(Tick(15));
    b.gpio_mut(PortId::A).set_external(1, Some(true));
    assert!(b.tim_irq(28));
}

#[test]
fn input_channels_ignore_software_ccr_writes_and_routing_off() {
    let mut b = setup(1, 1, 0);
    write(&mut b, tim::CCR1, 99);
    assert_eq!(read(&mut b, tim::CCR1), 0);
    b.write32(&(), m::GPIOA_BASE + gpio::MODER, 0).unwrap();
    b.set_now(Tick(10));
    b.gpio_mut(PortId::A).set_external(0, Some(true));
    assert_eq!(read(&mut b, tim::SR) & 2, 0);
}

#[test]
fn capture_uses_timer_clock_divider_and_rcc_gate_reset() {
    let mut b = setup(1, 1, 3);
    b.write32(&(), m::RCC_BASE + 0x08, 5 << 10).unwrap();
    b.set_now(Tick(17));
    b.gpio_mut(PortId::A).set_external(0, Some(true));
    assert_eq!(read(&mut b, tim::CCR1), 2);
    b.write32(&(), m::RCC_BASE + 0x40, 0).unwrap();
    b.set_now(Tick(20));
    b.gpio_mut(PortId::A).set_external(0, Some(false));
    b.set_now(Tick(21));
    b.gpio_mut(PortId::A).set_external(0, Some(true));
    assert_eq!(read(&mut b, tim::SR) & 2, 0);
    b.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x20, 1).unwrap();
    assert_eq!(read(&mut b, tim::CCER), 0);
    b.write32(&(), m::RCC_BASE + 0x20, 0).unwrap();
}

#[test]
fn gpio_pull_write_captures_at_the_write_tick() {
    let mut b = setup(1, 1, 0);
    b.set_now(Tick(19));
    b.write32(&(), m::GPIOA_BASE + gpio::PUPDR, 1).unwrap();
    assert_eq!(read(&mut b, tim::CCR1), 19);
}

#[test]
fn capture_count_matches_psc_and_apb_timer_dividers() {
    for psc in [0, 1, 3, 7] {
        for (apb_bits, timer_div) in [(0, 1u64), (5, 2), (6, 4)] {
            let mut b = setup(1, 1, psc);
            b.write32(&(), m::RCC_BASE + 0x08, apb_bits << 10).unwrap();
            let tick = 53u64;
            b.set_now(Tick(tick));
            b.gpio_mut(PortId::A).set_external(0, Some(true));
            assert_eq!(
                read(&mut b, tim::CCR1),
                (tick / timer_div / u64::from(psc + 1)) as u32
            );
        }
    }
}

#[test]
fn save_state_keeps_latched_ti_level_and_prescaler_phase() {
    let mut system = Stm32f411System::new(None);
    let bus = system.bus_mut();
    bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    bus.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    bus.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1).unwrap();
    bus.write32(&(), m::GPIOA_BASE + gpio::MODER, 2).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::ARR, 1000).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CCMR1, 1 | (2 << 2))
        .unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CCER, 1).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
    for tick in 1..=5 {
        bus.set_now(Tick(tick));
        bus.gpio_mut(PortId::A).set_external(0, Some(tick % 2 == 1));
    }
    let state = system.save_state().unwrap();
    let mut restored = Stm32f411System::new(None);
    restored.restore_state(&state).unwrap();
    for system in [&mut system, &mut restored] {
        let bus = system.bus_mut();
        bus.gpio_mut(PortId::A).set_external(0, Some(true));
        assert_eq!(read(bus, tim::SR) & 2, 0);
        bus.set_now(Tick(6));
        bus.gpio_mut(PortId::A).set_external(0, Some(false));
        bus.set_now(Tick(7));
        bus.gpio_mut(PortId::A).set_external(0, Some(true));
        assert_eq!(read(bus, tim::CCR1), 7);
    }
}

proptest! {
    #[test]
    fn capture_history_is_independent_of_time_splits(
        gaps in proptest::collection::vec(1u8..30, 1..40),
        psc in 0u32..8,
        polarity in prop_oneof![Just(1u32), Just(3), Just(0xb)],
    ) {
        let mut direct = setup(1, polarity, psc);
        let mut split = setup(1, polarity, psc);
        let mut tick = 0u64;
        let mut previous = 0u64;
        for (index, gap) in gaps.into_iter().enumerate() {
            tick += u64::from(gap);
            direct.set_now(Tick(tick));
            for t in previous + 1..=tick { split.set_now(Tick(t)); }
            previous = tick;
            let level = index % 2 == 0;
            direct.gpio_mut(PortId::A).set_external(0, Some(level));
            split.gpio_mut(PortId::A).set_external(0, Some(level));
            let a = (read(&mut direct, tim::SR), read(&mut direct, tim::CCR1));
            let b = (read(&mut split, tim::SR), read(&mut split, tim::CCR1));
            prop_assert_eq!(a, b);
        }
    }
}

// RM0383 §13.3.12, encoder direction table. TIM2 TI1 and TI2 on PA0/PA1.
#[test]
fn quadrature_from_pads_counts_both_directions() {
    for sms in 1..=3 {
        let mut b = setup(0x101, 0x11, 0);
        b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 0x11).unwrap();
        b.write32(&(), m::GPIOA_BASE + gpio::MODER, 10).unwrap();
        write(&mut b, tim::SMCR, sms);
        assert_eq!(b.take_unsupported(), None);
        for (i, pin) in [0, 1, 0, 1, 1, 0, 1, 0].into_iter().enumerate() {
            b.set_now(Tick(50 * (i as u64 + 1)));
            b.gpio_mut(PortId::A).set_external(pin, Some(i % 4 < 2));
            let n = read(&mut b, tim::CNT);
            if i == 3 {
                assert_eq!(n, if sms == 3 { 4 } else { 2 });
            }
            if i == 7 {
                assert_eq!(n, 0);
                assert_eq!(read(&mut b, tim::CR1) & 16, 16);
            }
        }
    }
}

// RM0383 §13.3.14. Gated mode preserves phase, trigger starts CEN.
#[test]
fn ti_slave_edges_control_internal_and_external_clocks() {
    for sms in 4..=7 {
        let mut t = Tim::new(TimId::Two);
        t.set_clock(true, 1, Tick(0));
        for (r, v) in [
            (tim::ARR, 100),
            (tim::SMCR, 0x50 | sms),
            (tim::CR1, u32::from(sms != 6)),
        ] {
            assert_eq!(t.write(r, v, !0, Tick(0)), None);
        }
        t.sample_input(0, true, Tick(5));
        t.sample_input(0, false, Tick(8));
        assert_eq!(t.read(tim::CNT, Tick(12)), [7, 3, 7, 1][sms as usize - 4]);
    }
}

// RM0383 §13.4.7 IC1F. Six fDTS/2 samples with CKD=2 and a divided kernel clock.
#[test]
fn input_filter_rejects_short_pulses_and_schedules_qualified_capture() {
    let mut t = Tim::new(TimId::Two);
    t.set_clock(true, 2, Tick(0));
    for (r, v) in [
        (tim::ARR, 1000),
        (tim::CCMR1, 0x41),
        (tim::CCER, 1),
        (tim::CR1, 0x101),
    ] {
        assert_eq!(t.write(r, v, !0, Tick(0)), None);
    }
    t.sample_input(0, true, Tick(0));
    assert_eq!(t.next_event(), Some(Tick(48)));
    t.sample_input(0, false, Tick(47));
    t.sample_input(0, true, Tick(56));
    assert_eq!(t.read(tim::SR, Tick(103)) & 2, 0);
    assert_eq!(t.read(tim::CCR1, Tick(104)), 52);
}

// RM0383 §§12–13, timer synchronization and TIMx internal trigger connection.
#[test]
fn itr_chain_clocks_from_update_without_interrupts() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::RCC_BASE + 0x40, 7).unwrap();
    for (base, arr, smcr) in [
        (m::TIM4_BASE, 99, 0x27),
        (m::TIM3_BASE, 2, 0x97),
        (m::TIM2_BASE, 3, 0),
    ] {
        for (off, val) in [
            (tim::ARR, arr),
            (tim::CR2, 32),
            (tim::SMCR, smcr),
            (tim::CR1, 1),
        ] {
            b.write32(&(), base + off, val).unwrap();
        }
    }
    assert_eq!(b.take_unsupported(), None);
    b.set_now(Tick(41));
    assert_eq!(b.read32(&(), m::TIM3_BASE + tim::CNT).unwrap(), 1);
    assert_eq!(b.read32(&(), m::TIM4_BASE + tim::CNT).unwrap(), 3);
}

// RM0383 §13, gated mode samples the level of TRGI.
#[test]
fn itr_gate_starts_with_an_already_enabled_master() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::RCC_BASE + 0x40, 3).unwrap();
    write(&mut b, tim::CR2, 16);
    write(&mut b, tim::CR1, 1);
    b.set_now(Tick(17));
    b.write32(&(), m::TIM3_BASE + tim::ARR, 99).unwrap();
    b.write32(&(), m::TIM3_BASE + tim::SMCR, 0x15).unwrap();
    b.write32(&(), m::TIM3_BASE + tim::CR1, 1).unwrap();
    b.set_now(Tick(23));
    write(&mut b, tim::CR1, 0);
    b.set_now(Tick(28));
    assert_eq!(b.read32(&(), m::TIM3_BASE + tim::CNT).unwrap(), 6);
}

// RM0383 §§13.4.3, 13.4.7 and table 53. ITR0 feeds IC1 independently of SMS.
#[test]
fn trc_prescales_master_pulses_and_captures_before_slave_reset() {
    let mut b = setup(3 | 4, 1, 0);
    b.write32(&(), m::RCC_BASE + 0x44, 1).unwrap();
    for tick in [5, 11, 18, 23] {
        b.set_now(Tick(tick));
        if tick == 18 {
            write(&mut b, tim::SMCR, 4);
        }
        b.write32(&(), m::TIM1_BASE + tim::EGR, 1).unwrap();
        assert_eq!(
            read(&mut b, tim::CCR1),
            match tick {
                5 => 0,
                11 | 18 => 11,
                _ => 5,
            }
        );
    }
    assert_eq!(read(&mut b, tim::CNT), 0);
    assert_eq!(b.take_unsupported(), None);
}

// RM0383 §13.4.2. XOR precedes the TI1 capture filter.
#[test]
fn ti1s_combines_three_pads_but_keeps_ti2_independent() {
    let mut t = Tim::new(TimId::Two);
    t.set_clock(true, 1, Tick(0));
    for (r, v) in [
        (tim::CR2, 128),
        (tim::CCMR1, 0x101),
        (tim::CCER, 0x1b),
        (tim::CR1, 1),
    ] {
        assert_eq!(t.write(r, v, !0, Tick(0)), None);
    }
    for (tick, pin) in [(5, 0), (8, 1), (12, 2)] {
        t.sample_input(pin, true, Tick(tick));
        assert_eq!(t.peek(tim::CCR1), tick as u32);
    }
    assert_eq!(t.peek(tim::CCR2), 8);
}
// RM0383 tables 49 and 53 allow TIM1 and TIM2 to reset each other.
// The manuals do not specify delays around a loop. Deliver each edge once per cascade.
#[test]
fn cyclic_reset_returns_to_the_origin_and_drains() {
    use mimop_stm32f4::tim::TimDmaRequests;
    let mut r = TimDmaRequests::<8>::default();
    let mut timers = TimId::ALL.map(Tim::new);
    for (i, sm) in [(0, 0x14), (1, 4)] {
        timers[i].set_clock(true, 1, Tick(0));
        assert_eq!(r.write(i, &mut timers[i], tim::SMCR, sm, !0, Tick(0)), None);
        r.propagate(&mut timers, Tick(0));
    }
    for at in [Tick(3), Tick(7)] {
        r.write(0, &mut timers[0], tim::EGR, 1, !0, at);
        assert!(r.propagate(&mut timers, at));
        assert!(!r.propagate(&mut timers, at));
        for t in &mut timers[..2] {
            assert_ne!(t.peek(tim::SR) & 64, 0);
            t.write(tim::SR, 0, !0, at);
        }
    }
}
// RM0383 §13.3.11. ETRF clears PWM until update even after ETR falls.
#[test]
fn etrf_latches_clear_through_the_rest_of_the_cycle() {
    let mut t = Tim::new(TimId::Two);
    t.set_clock(true, 1, Tick(0));
    for (r, v) in [
        (tim::ARR, 9),
        (tim::CCR1, 8),
        (tim::CCMR1, 0xe0),
        (tim::CCER, 1),
        (tim::CR1, 1),
    ] {
        assert_eq!(t.write(r, v, !0, Tick(0)), None);
    }
    assert_eq!(t.output(0), Some(true));
    t.sample_aux(0, true, Tick(2));
    t.sample_aux(0, false, Tick(3));
    assert_eq!(t.output(0), Some(false));
    assert_eq!(
        t.output_deadline(&[true, false, false, false]),
        Some(Tick(10))
    );
    t.sync(Tick(10));
    assert_eq!(t.output(0), Some(true));
}

/// RM0383 §12.3.18. The interfacing timer of a Hall sensor captures the time
/// between two changes of the combined inputs and restarts from 0.
#[test]
fn hall_interface_captures_ti1f_ed_before_the_reset() {
    for filter in [0, 1 << 4] {
        for polarity in [0, 2, 10] {
            let mut t = Tim::new(TimId::Two);
            t.set_clock(true, 1, Tick(0));
            for (r, v) in [
                (tim::CR2, 128),
                (tim::CCMR1, 3 | filter),
                (tim::SMCR, 4 << 4 | 4),
                (tim::CCER, 1 | polarity),
                (tim::CR1, 1),
            ] {
                assert_eq!(t.write(r, v, !0, Tick(0)), None);
            }
            let delay = if filter == 0 { 0 } else { 2 };
            let mut last = 0;
            for (i, (tick, pin, high)) in [
                (50, 0, true),
                (120, 1, true),
                (200, 2, true),
                (330, 0, false),
                (420, 1, false),
            ]
            .into_iter()
            .enumerate()
            {
                t.sample_input(pin, high, Tick(tick));
                t.sync(Tick(tick + delay));
                let wait = if i == 0 { delay as u32 } else { 0 };
                assert_eq!(t.peek(tim::CCR1), (tick - last) as u32 + wait, "{tick}");
                assert_eq!(t.peek(tim::CNT), 0);
                assert_eq!(t.read(tim::SR, Tick(tick + delay)) & 2, 2);
                t.write(tim::SR, 0, !0, Tick(tick + delay));
                last = tick;
            }
        }
    }
}

/// RM0383 §12.3.17. With OCxFE the trigger starts the pulse without the delay.
#[test]
fn fast_enable_forces_the_compare_level_until_the_update() {
    // PWM mode 2 goes active at the match, PWM mode 1 inactive.
    for (mode, fast, before, pulse) in [
        (7, 0, [false; 2], [false, true]),
        (7, 4, [false; 2], [true, true]),
        (6, 0, [true; 2], [true, false]),
        (6, 4, [true; 2], [false, false]),
    ] {
        let mut t = Tim::new(TimId::Two);
        t.set_clock(true, 1, Tick(0));
        for (r, v) in [
            (tim::ARR, 99),
            (tim::CCR1, 40),
            (tim::CCMR1, mode << 4 | fast),
            (tim::SMCR, 6 << 4 | 6),
            (tim::CCER, 1),
            (tim::CR1, 8),
        ] {
            assert_eq!(t.write(r, v, !0, Tick(0)), None);
        }
        assert_eq!(t.output(0), Some(before[0]));
        t.sample_input(1, true, Tick(10));
        let routed = [true, false, false, false];
        let mut level = t.output(0);
        for tick in 10..130 {
            t.sync(Tick(tick));
            let now = t.output(0);
            assert_eq!(
                now,
                Some(match tick {
                    10..50 => pulse[0],
                    50..110 => pulse[1],
                    _ => before[1],
                }),
                "{mode} {fast} {tick}"
            );
            assert_eq!(now, level, "{mode} {fast} {tick}");
            // The deadline announces every change of the pad.
            level = match t.output_deadline(&routed) {
                Some(d) if d == Tick(tick + 1) => {
                    let mut next = t.clone();
                    next.sync(d);
                    next.output(0)
                }
                _ => now,
            };
        }
        assert_eq!(t.peek(tim::CR1) & 1, 0);
    }
}
