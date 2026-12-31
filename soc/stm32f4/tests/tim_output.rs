use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::{
    bus::Stm32f411Bus,
    gpio::reg as gpio,
    memory_map as m,
    tim::{Tim, TimId, reg as tim},
};
use proptest::prelude::*;

fn pwm_bus() -> Stm32f411Bus {
    let mut b = Stm32f411Bus::new(None);
    b.set_pad_edge_recording(true);
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1 << 20).unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::MODER, 2 << 10)
        .unwrap();
    b.write32(&(), m::TIM2_BASE + tim::ARR, 9).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCR1, 4).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCMR1, 6 << 4).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCER, 1).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
    b
}

#[test]
fn pb11_has_no_timer_af_pad() {
    assert_eq!(
        mimop_stm32f4::af::timer_route(mimop_stm32f4::gpio::PortId::B, 11, 1),
        None
    );
}

#[test]
fn pwm_edges_survive_a_late_set_now_and_splits() {
    let mut a = pwm_bus();
    let mut b = pwm_bus();
    a.take_pad_edges();
    b.take_pad_edges();
    a.set_now(Tick(35));
    for t in 1..=35 {
        b.set_now(Tick(t));
    }
    let edges = a.take_pad_edges();
    assert_eq!(edges, b.take_pad_edges());
    assert_eq!(
        edges
            .iter()
            .map(|e| (e.tick.0, e.level))
            .collect::<Vec<_>>(),
        vec![
            (4, false),
            (10, true),
            (14, false),
            (20, true),
            (24, false),
            (30, true),
            (34, false)
        ]
    );
}

#[test]
fn output_enable_is_supported_and_pwm_deadline_is_eager() {
    let mut b = pwm_bus();
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(b.next_event(), Some(Tick(4)));
    assert_ne!(
        b.gpio(mimop_stm32f4::gpio::PortId::A).pad_levels() & (1 << 5),
        0
    );
}

#[test]
fn compare_modes_forced_modes_and_frozen_level() {
    for (mode, expected) in [(0, false), (1, true), (2, false), (3, true)] {
        let mut t = Tim::new(TimId::Two);
        t.set_clock(true, 1, Tick(0));
        t.write(tim::ARR, 5, !0, Tick(0));
        t.write(tim::CCR1, 2, !0, Tick(0));
        t.write(tim::CCMR1, mode << 4, !0, Tick(0));
        t.write(tim::CCER, 1, !0, Tick(0));
        t.write(tim::CR1, 1, !0, Tick(0));
        t.sync(Tick(2));
        assert_eq!(t.output(0), Some(expected), "mode={mode}");
        t.write(tim::CCMR1, 0, !0, Tick(2));
        assert_eq!(t.output(0), Some(expected), "frozen mode={mode}");
        t.write(tim::CCMR1, 5 << 4, !0, Tick(3));
        assert_eq!(t.output(0), Some(true));
        t.write(tim::CCMR1, 4 << 4, !0, Tick(3));
        assert_eq!(t.output(0), Some(false));
    }
}

#[test]
fn tim1_output_control_rows_and_unsupported_features() {
    let mut t = Tim::new(TimId::One);
    t.write(tim::CCMR1, 5 << 4, !0, Tick(0));
    t.write(tim::CCER, 1, !0, Tick(0));
    assert_eq!(t.output(0), None);
    t.write(tim::CR2, 1 << 8, !0, Tick(0));
    t.write(tim::BDTR, 1 << 10, !0, Tick(0));
    assert_eq!(t.output(0), Some(true));
    t.write(tim::BDTR, 1 << 15, !0, Tick(0));
    assert_eq!(t.output(0), Some(true));
    t.write(tim::CCER, 0, !0, Tick(0));
    assert_eq!(t.output(0), None);
    t.write(tim::BDTR, (1 << 15) | (1 << 11), !0, Tick(0));
    assert_eq!(t.output(0), None);
    t.write(tim::BDTR, 1 << 10, !0, Tick(0));
    assert_eq!(t.output(0), None);
    t.write(tim::CCER, 1, !0, Tick(0));
    assert_eq!(t.output(0), Some(true));
    t.write(tim::BDTR, 0, !0, Tick(0));
    assert_eq!(t.output(0), None);
    assert_eq!(t.write(tim::CCER, 4, !0, Tick(0)), None);
    t.write(tim::BDTR, 1 << 15, !0, Tick(0));
    assert_eq!(t.output(4), Some(true));
    t.write(tim::CCER, 5, !0, Tick(0));
    assert_eq!(t.output(4), Some(false));
    assert_eq!(t.write(tim::BDTR, 1 << 12, !0, Tick(0)), None);
}

#[test]
fn pwm_falling_edge_latches_exti_at_the_same_boundary() {
    use mimop_stm32f4::system::Stm32f411System;
    let setup = || {
        let mut s = Stm32f411System::new(None);
        let mut image = [0xff; 16];
        image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
        image[8..10].copy_from_slice(&0xe7feu16.to_le_bytes());
        s.bus_mut().load_flash(0, &image);
        s.reset().unwrap();
        s.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
        s.cpu_write32(m::RCC_BASE + 0x40, 1).unwrap();
        s.cpu_write32(m::GPIOA_BASE + gpio::AFRL, 1 << 20).unwrap();
        s.cpu_write32(m::GPIOA_BASE + gpio::MODER, 2 << 10).unwrap();
        s.cpu_write32(m::EXTI_BASE + 0x0c, 1 << 5).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::ARR, 9).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::CCR1, 4).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::CCMR1, 6 << 4).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::CCER, 1).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::CR1, 1).unwrap();
        s
    };
    let mut stepped = setup();
    let mut batched = setup();
    for _ in 0..3 {
        stepped.step_one();
    }
    assert_eq!(
        stepped.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & (1 << 5),
        0
    );
    stepped.step_one();
    batched.run_until(Tick(4));
    assert_eq!(
        stepped.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & (1 << 5),
        1 << 5
    );
    assert_eq!(stepped.snapshot(), batched.snapshot());
}

#[test]
fn preloaded_compare_changes_on_update_and_one_pulse_stops() {
    let mut t = Tim::new(TimId::Three);
    t.set_clock(true, 1, Tick(0));
    t.write(tim::ARR, 9, !0, Tick(0));
    t.write(tim::CCMR1, (6 << 4) | (1 << 3), !0, Tick(0));
    t.write(tim::CCR1, 4, !0, Tick(0));
    t.write(tim::EGR, 1, !0, Tick(0));
    t.write(tim::CCER, 1, !0, Tick(0));
    t.write(tim::CR1, 1, !0, Tick(0));
    t.write(tim::CCR1, 7, !0, Tick(1));
    assert_eq!(
        t.output_deadline(&[true, false, false, false]),
        Some(Tick(4))
    );
    t.sync(Tick(10));
    assert_eq!(
        t.output_deadline(&[true, false, false, false]),
        Some(Tick(17))
    );

    let mut pulse = Tim::new(TimId::Two);
    pulse.set_clock(true, 1, Tick(0));
    pulse.write(tim::ARR, 9, !0, Tick(0));
    pulse.write(tim::CCR1, 4, !0, Tick(0));
    pulse.write(tim::CCMR1, 7 << 4, !0, Tick(0));
    pulse.write(tim::CCER, 1, !0, Tick(0));
    pulse.write(tim::CR1, 9, !0, Tick(0));
    pulse.sync(Tick(4));
    assert_eq!(pulse.output(0), Some(true));
    pulse.sync(Tick(10));
    assert_eq!(pulse.output(0), Some(false));
    assert_eq!(pulse.next_event(), None);
    pulse.sync(Tick(100));
    assert_eq!(pulse.output(0), Some(false));
}

#[test]
fn routing_after_unobserved_timer_cycles_uses_current_counter_phase() {
    let mut b = Stm32f411Bus::new(None);
    b.set_pad_edge_recording(true);
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::ARR, 9).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCR1, 4).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCMR1, 6 << 4).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCER, 1).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
    assert_eq!(b.next_event(), None);
    b.set_now(Tick(25));
    b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1 << 20).unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::MODER, 2 << 10)
        .unwrap();
    assert_eq!(
        b.gpio(mimop_stm32f4::gpio::PortId::A).pad_levels() & (1 << 5),
        0
    );
    assert_eq!(b.next_event(), Some(Tick(30)));
    b.set_now(Tick(30));
    assert_ne!(
        b.gpio(mimop_stm32f4::gpio::PortId::A).pad_levels() & (1 << 5),
        0
    );
}

#[test]
fn firmware_polling_idr_tracks_pwm_in_step_and_batch_modes() {
    use mimop_stm32f4::system::Stm32f411System;
    let setup = || {
        let mut s = Stm32f411System::new(None);
        let mut image = [0xff; 16];
        image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
        image[8..10].copy_from_slice(&0x6801u16.to_le_bytes());
        image[10..12].copy_from_slice(&0xe7fdu16.to_le_bytes());
        s.bus_mut().load_flash(0, &image);
        s.reset().unwrap();
        s.cpu_mut().r[0] = m::GPIOA_BASE + gpio::IDR;
        s.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
        s.cpu_write32(m::RCC_BASE + 0x40, 1).unwrap();
        s.cpu_write32(m::GPIOA_BASE + gpio::AFRL, 1 << 20).unwrap();
        s.cpu_write32(m::GPIOA_BASE + gpio::MODER, 2 << 10).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::ARR, 9).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::CCR1, 4).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::CCMR1, 6 << 4).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::CCER, 1).unwrap();
        s.cpu_write32(m::TIM2_BASE + tim::CR1, 1).unwrap();
        s
    };
    // RM0383 §§13.3.2, 13.3.9. Resume on either slope of a PWM period.
    use mimop::state::SaveState;
    let mut seed = 37u32;
    for mode in [0, 16, 32, 64, 96] {
        for _ in 0..10 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let end = 20 + u64::from(seed % 200);
            let mut a = setup();
            a.cpu_write32(m::TIM2_BASE + tim::CR1, 0).unwrap();
            a.cpu_write32(m::TIM2_BASE + tim::CR1, mode | 1).unwrap();
            a.cpu_write32(m::TIM2_BASE + tim::EGR, 1).unwrap();
            a.run_until(Tick(end / 2));
            let mut b = setup();
            b.restore_state(&a.save_state().unwrap()).unwrap();
            while a.current_tick().0 < end {
                assert!(a.step_one());
            }
            b.run_until(Tick(end));
            assert_eq!(a.snapshot(), b.snapshot(), "mode={mode} end={end}");
        }
    }
}

#[test]
fn rcc_timer_reset_releases_af_drive_at_reset_tick() {
    let mut b = pwm_bus();
    b.set_now(Tick(2));
    assert_eq!(
        b.gpio(mimop_stm32f4::gpio::PortId::A).drive()[5],
        mimop_stm32f4::gpio::PinDrive::High
    );
    b.write32(&(), m::RCC_BASE + 0x20, 1).unwrap();
    assert_eq!(
        b.gpio(mimop_stm32f4::gpio::PortId::A).drive()[5],
        mimop_stm32f4::gpio::PinDrive::Undriven
    );
    assert_eq!(b.next_event(), None);
}

#[test]
fn pwm_edge_ticks_include_apb_and_prescaler_dividers() {
    let mut b = Stm32f411Bus::new(None);
    b.set_pad_edge_recording(true);
    b.write32(&(), m::RCC_BASE + 0x08, 0b101 << 10).unwrap();
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1 << 20).unwrap();
    b.write32(&(), m::GPIOA_BASE + gpio::MODER, 2 << 10)
        .unwrap();
    b.write32(&(), m::TIM2_BASE + tim::PSC, 1).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::ARR, 3).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCR1, 2).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCMR1, 6 << 4).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::EGR, 1).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CCER, 1).unwrap();
    b.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
    b.take_pad_edges();
    assert_eq!(b.next_event(), Some(Tick(8)));
    b.set_now(Tick(40));
    assert_eq!(
        b.take_pad_edges()
            .iter()
            .map(|e| (e.tick.0, e.level))
            .collect::<Vec<_>>(),
        vec![(8, false), (16, true), (24, false), (32, true), (40, false)]
    );
}

proptest! {
    #[test]
    fn analytic_pwm_edges_match_counter_clock_reference(
        psc in 0u32..5, arr in 2u32..20, ccr in 0u32..23,
        start in 0u32..30, inverse in any::<bool>(), polarity in any::<bool>(),
        split in 1u64..100,
    ) {
        let start = start % (arr + 1);
        let mut b = Stm32f411Bus::new(None);
        b.set_pad_edge_recording(true);
        b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
        b.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
        b.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1 << 20).unwrap();
        b.write32(&(), m::GPIOA_BASE + gpio::MODER, 2 << 10).unwrap();
        b.write32(&(), m::TIM2_BASE + tim::PSC, psc).unwrap();
        b.write32(&(), m::TIM2_BASE + tim::ARR, arr).unwrap();
        b.write32(&(), m::TIM2_BASE + tim::CCR1, ccr).unwrap();
        b.write32(&(), m::TIM2_BASE + tim::CCMR1, (if inverse { 7 } else { 6 }) << 4).unwrap();
        b.write32(&(), m::TIM2_BASE + tim::EGR, 1).unwrap();
        b.write32(&(), m::TIM2_BASE + tim::CNT, start).unwrap();
        b.write32(&(), m::TIM2_BASE + tim::CCER, 1 | if polarity { 2 } else { 0 }).unwrap();
        b.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
        b.take_pad_edges();
        b.set_now(Tick(split));
        b.set_now(Tick(100));
        let actual: Vec<_> = b.take_pad_edges().into_iter().filter(|e| e.pin == 5).map(|e| (e.tick.0, e.level)).collect();
        let level = |t: u64| {
            let cnt = (start as u64 + t / (psc as u64 + 1)) % (arr as u64 + 1);
            ((cnt < ccr as u64) ^ inverse) ^ polarity
        };
        let expected: Vec<_> = (1..=100).filter(|&t| level(t) != level(t-1)).map(|t| (t, level(t))).collect();
        prop_assert_eq!(actual, expected);
    }
}

#[test]
fn unrouted_update_interrupts_have_only_update_deadlines() {
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::ARR, 9).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CCR1, 4).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CCMR1, 6 << 4).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CCER, 1).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::DIER, 1).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
    for update in 1..=8 {
        assert_eq!(bus.next_event(), Some(Tick(update * 10)));
        bus.set_now(Tick(update * 10));
    }
}

#[test]
fn host_gpio_input_changes_preserve_unrouted_timer_deadline() {
    use mimop_stm32f4::gpio::PortId;
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::ARR, 9).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::DIER, 1).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
    let deadline = bus.next_event();
    for level in [Some(true), Some(false), None] {
        bus.gpio_mut(PortId::A).set_external(0, level);
        assert_eq!(bus.next_event(), deadline);
    }
}

#[test]
fn gpio_mut_route_uses_current_timer_phase() {
    use mimop_stm32f4::gpio::PortId;
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    bus.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::ARR, 9).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CCR1, 4).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CCMR1, 6 << 4).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CCER, 1).unwrap();
    bus.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
    bus.set_now(Tick(25));
    {
        let mut gpio = bus.gpio_mut(PortId::A);
        gpio.write(gpio::AFRL, 1 << 20, !0);
        gpio.write(gpio::MODER, 2 << 10, !0);
    }
    assert_eq!(bus.next_event(), Some(Tick(30)));
}

// RM0383 §§12.3.11–12, 12.4.18. Delay only turn-on, including the N side.
#[test]
fn complementary_non_overlap_and_software_break() {
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    for (r, v) in [
        (tim::ARR, 9),
        (tim::CCR1, 4),
        (tim::CCMR1, 0x60),
        (tim::CCER, 5),
        (tim::BDTR, 0xc402),
        (tim::CR1, 1),
    ] {
        assert_eq!(t.write(r, v, !0, Tick(0)), None);
    }
    for (tick, a, b) in [
        (2, true, false),
        (4, false, false),
        (6, false, true),
        (10, false, false),
        (12, true, false),
    ] {
        t.sync(Tick(tick));
        assert_eq!((t.output(0), t.output(4)), (Some(a), Some(b)));
    }
    t.write(tim::EGR, 128, !0, Tick(12));
    assert_eq!(t.output(0), Some(false));
    t.sync(Tick(20));
    assert_ne!(t.peek(tim::BDTR) & 0x8000, 0);
}

// RM0383 §§12.4.2, 12.4.6, 12.4.18. COMG transfers channel controls together.
#[test]
fn commutation_and_lock_are_independent() {
    let mut t = Tim::new(TimId::One);
    let write = |t: &mut Tim, r, v| assert_eq!(t.write(r, v, !0, Tick(0)), None);
    write(&mut t, tim::CR2, 1);
    write(&mut t, tim::BDTR, 0x8000);
    write(&mut t, tim::CCER, 5);
    write(&mut t, tim::CCMR1, 0x50);
    assert_eq!(t.output(0), None);
    write(&mut t, tim::EGR, 32);
    assert_eq!(t.output(0), Some(true));
    write(&mut t, tim::CCMR1, 0x40);
    assert_eq!(t.output(0), Some(true));
    write(&mut t, tim::EGR, 32);
    assert_eq!(t.output(0), Some(false));
    write(&mut t, tim::BDTR, 0x8300);
    assert_eq!(t.peek(tim::BDTR), 0x8000);
    t.reset(Tick(0));
    write(&mut t, tim::BDTR, 0x8301);
    write(&mut t, tim::CCMR1, 0x68);
    write(&mut t, tim::CCER, 3);
    write(&mut t, tim::BDTR, 0);
    assert_eq!(t.peek(tim::CCMR1), 0);
    assert_eq!(t.peek(tim::CCER), 1);
    assert_eq!(t.peek(tim::BDTR), 0x301);
}

// RM0383 §§12.3.12, 13.3.3. ETPS divides selected edges, and a held break overrides MOE.
#[test]
fn external_clock_and_break_polarity() {
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    for (r, v) in [
        (tim::ARR, 9),
        (tim::SMCR, 0x5000),
        (tim::BDTR, 0xb000),
        (tim::CR1, 1),
    ] {
        assert_eq!(t.write(r, v, !0, Tick(0)), None);
    }
    for tick in 1..=8 {
        t.sample_aux(0, tick % 2 == 1, Tick(tick * 5));
    }
    assert_eq!(t.peek(tim::CNT), 2);
    t.sample_aux(1, true, Tick(50));
    assert_eq!(t.peek(tim::BDTR) & 0x8000, 0);
    t.write(tim::BDTR, 0xb000, !0, Tick(51));
    assert_eq!(t.peek(tim::BDTR) & 0x8000, 0);
    assert_ne!(t.peek(tim::SR) & 128, 0);
}
