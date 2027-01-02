mod common;
use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32g071::bus::Stm32g071Bus;
use mimop_stm32g071::tim::{Tim, TimId};

#[test]
fn tim2_ti1_reset_mode_captures_period_before_reset() {
    // RM0444 TIM2 PWM input: SMS=100 resets CNT on TI1FP1 after CCR1 captures it.
    use mimop_stm32g071::tim::reg;
    let mut tim = Tim::new(TimId::Two);
    tim.set_clock(true, 1, Tick(0));
    tim.write(reg::ARR, u32::MAX, u32::MAX, Tick(0));
    tim.write(reg::CCMR1, 1, u32::MAX, Tick(0));
    tim.write(reg::CCER, 1, u32::MAX, Tick(0));
    assert_eq!(tim.write(reg::SMCR, 0x54, u32::MAX, Tick(0)), None);
    tim.write(reg::CR1, 1, u32::MAX, Tick(0));
    tim.prime_input(0, false);
    assert!(tim.sample_input(0, true, Tick(1000)));
    assert_eq!(tim.peek(reg::CCR1), 1000);
    assert_eq!(tim.peek(reg::CNT), 0);
    tim.sample_input(0, false, Tick(2000));
    assert!(tim.sample_input(0, true, Tick(3000)));
    assert_eq!(tim.peek(reg::CCR1), 2000);
    assert_eq!(tim.peek(reg::CNT), 0);
}

#[test]
fn tim2_reset_trigger_uses_ti1fp1_polarity_without_capture_enable() {
    use mimop_stm32g071::tim::reg;
    for (polarity, first, second) in [(0, true, false), (1 << 1, false, true), (0xa, true, true)] {
        let mut tim = Tim::new(TimId::Two);
        tim.set_clock(true, 1, Tick(0));
        tim.write(reg::ARR, 100, u32::MAX, Tick(0));
        tim.write(reg::CCER, polarity, u32::MAX, Tick(0));
        tim.write(reg::SMCR, 0x54, u32::MAX, Tick(0));
        tim.write(reg::CR1, 1, u32::MAX, Tick(0));
        tim.prime_input(0, false);
        tim.sample_input(0, true, Tick(3));
        assert_eq!(
            tim.peek(reg::CNT),
            if first { 0 } else { 3 },
            "{polarity:#x} rising"
        );
        tim.sample_input(0, false, Tick(5));
        assert_eq!(
            tim.peek(reg::CNT),
            if second { 0 } else { 2 },
            "{polarity:#x} falling"
        );
        assert_eq!(tim.peek(reg::SR) & (1 << 1), 0);
    }
}

#[test]
fn tim2_reset_trigger_sets_tif_and_respects_urs_for_uif() {
    use mimop_stm32g071::tim::reg;
    for urs in [false, true] {
        let mut tim = Tim::new(TimId::Two);
        tim.set_clock(true, 1, Tick(0));
        tim.write(reg::ARR, 100, u32::MAX, Tick(0));
        tim.write(reg::SMCR, 0x54, u32::MAX, Tick(0));
        tim.write(reg::DIER, 1 << 6, u32::MAX, Tick(0));
        tim.write(reg::CR1, 1 | (u32::from(urs) << 2), u32::MAX, Tick(0));
        tim.prime_input(0, false);
        tim.sample_input(0, true, Tick(3));
        assert_eq!(tim.peek(reg::SR) & 0x41, 0x40 | u32::from(!urs));
        assert!(tim.trigger_commutation_irq());
        assert!(tim.irq());
    }
}

#[test]
fn tim2_reset_trigger_transfers_arr_and_psc_preloads() {
    use mimop_stm32g071::tim::reg;
    let mut tim = Tim::new(TimId::Two);
    tim.set_clock(true, 1, Tick(0));
    tim.write(reg::ARR, 100, u32::MAX, Tick(0));
    tim.write(reg::CR1, 1 | (1 << 7), u32::MAX, Tick(0));
    tim.write(reg::EGR, 1, u32::MAX, Tick(0));
    tim.write(reg::SR, 0, u32::MAX, Tick(0));
    tim.write(reg::ARR, 3, u32::MAX, Tick(0));
    tim.write(reg::PSC, 1, u32::MAX, Tick(0));
    tim.write(reg::SMCR, 0x54, u32::MAX, Tick(0));
    tim.prime_input(0, false);
    tim.sample_input(0, true, Tick(5));
    assert_eq!(tim.peek(reg::CNT), 0);
    tim.sync(Tick(11));
    assert_eq!(tim.peek(reg::CNT), 3);
    tim.sync(Tick(13));
    assert_eq!(tim.peek(reg::CNT), 0);
}

#[test]
fn tim2_reset_trigger_transfers_output_compare_preload() {
    use mimop_stm32g071::tim::reg;
    let mut tim = Tim::new(TimId::Two);
    tim.set_clock(true, 1, Tick(0));
    tim.write(reg::ARR, 100, u32::MAX, Tick(0));
    tim.write(reg::CCMR1, 0x6800, u32::MAX, Tick(0));
    tim.write(reg::CCER, 1 << 4, u32::MAX, Tick(0));
    tim.write(reg::CCR2, 1, u32::MAX, Tick(0));
    tim.write(reg::EGR, 1, u32::MAX, Tick(0));
    tim.write(reg::CCR2, 3, u32::MAX, Tick(0));
    tim.write(reg::SMCR, 0x54, u32::MAX, Tick(0));
    tim.write(reg::CR1, 1, u32::MAX, Tick(0));
    tim.prime_input(0, false);
    tim.sample_input(0, true, Tick(5));
    tim.sync(Tick(6));
    assert_eq!(tim.output(1), Some(true));
    tim.sync(Tick(8));
    assert_eq!(tim.output(1), Some(false));
}

#[test]
fn tim2_falling_capture_latches_counter_before_reset() {
    use mimop_stm32g071::tim::reg;
    let mut tim = Tim::new(TimId::Two);
    tim.set_clock(true, 1, Tick(0));
    tim.write(reg::ARR, 100, u32::MAX, Tick(0));
    tim.write(reg::CCMR1, 1, u32::MAX, Tick(0));
    tim.write(reg::CCER, 1 | (1 << 1), u32::MAX, Tick(0));
    tim.write(reg::SMCR, 0x54, u32::MAX, Tick(0));
    tim.write(reg::CR1, 1, u32::MAX, Tick(0));
    tim.prime_input(0, true);
    tim.sample_input(0, false, Tick(7));
    assert_eq!(tim.peek(reg::CCR1), 7);
    assert_eq!(tim.peek(reg::CNT), 0);
    assert_eq!(tim.peek(reg::SR) & 0x43, 0x43);
}

#[test]
fn tim2_bus_routes_reset_trigger_without_capture_channel() {
    use mimop_stm32g071::gpio::PortId;
    use mimop_stm32g071::tim::reg;
    let mut bus = Stm32g071Bus::new(None);
    let tim2 = TimId::Two.base();
    bus.write32(&(), RCC + 0x34, 1).unwrap();
    bus.write32(&(), RCC + 0x3c, 1).unwrap();
    bus.write32(&(), 0x5000_0020, 2).unwrap();
    bus.write32(&(), 0x5000_0000, 2).unwrap();
    bus.write32(&(), tim2 + reg::ARR, 100).unwrap();
    bus.write32(&(), tim2 + reg::SMCR, 0x54).unwrap();
    bus.write32(&(), tim2 + reg::CR1, 1).unwrap();
    bus.set_external(PortId::A, 0, Some(false));
    bus.set_tick(Tick(5));
    bus.set_external(PortId::A, 0, Some(true));
    assert_eq!(bus.read32(&(), tim2 + reg::CNT).unwrap(), 0);
    assert_ne!(bus.read32(&(), tim2 + reg::SR).unwrap() & (1 << 6), 0);
}
use roxmltree::Document;

const RCC: u32 = 0x4002_1000;
const TIM6: u32 = 0x4000_1000;

#[test]
fn instance_register_resets_and_supported_masks_follow_svd() {
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let mut bus = Stm32g071Bus::new(None);
    for (i, id) in TimId::ALL.into_iter().enumerate() {
        let name = [
            "TIM1", "TIM2", "TIM3", "TIM6", "TIM7", "TIM14", "TIM15", "TIM16", "TIM17",
        ][i];
        let mut peripheral = doc
            .descendants()
            .find(|p| {
                p.has_tag_name("peripheral")
                    && p.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(name))
            })
            .unwrap();
        if let Some(parent) = peripheral.attribute("derivedFrom") {
            peripheral = doc
                .descendants()
                .find(|p| {
                    p.has_tag_name("peripheral")
                        && p.children()
                            .any(|c| c.has_tag_name("name") && c.text() == Some(parent))
                })
                .unwrap();
        }
        let timer = Tim::new(id);
        let (gate, bit) = id.gate();
        bus.write32(&(), RCC + gate, bus.rcc.read(gate) | (1 << bit))
            .unwrap();
        for register in peripheral
            .descendants()
            .filter(|r| r.has_tag_name("register"))
        {
            let off = u32::from_str_radix(
                register
                    .children()
                    .find(|c| c.has_tag_name("addressOffset"))
                    .unwrap()
                    .text()
                    .unwrap()
                    .trim_start_matches("0x"),
                16,
            )
            .unwrap();
            let reset = register
                .children()
                .find(|c| c.has_tag_name("resetValue"))
                .map(|c| {
                    u32::from_str_radix(c.text().unwrap().trim_start_matches("0x"), 16).unwrap()
                })
                .unwrap_or(0);
            // RM0444 §§22–25 reset ARR to the counter width mask.
            assert_eq!(
                bus.read32(&(), id.base() + off).unwrap(),
                if off == 0x2c {
                    if id == TimId::Two { u32::MAX } else { 65535 }
                } else if off == 0x60 && matches!(id, TimId::Sixteen | TimId::Seventeen) {
                    // RM0444 §§25.6.17 and 25.6.19 reset BKINE high.
                    1
                } else {
                    reset
                },
                "{name} reset offset {off:#x}"
            );
            let mut svd_mask = 0u32;
            for field in register.descendants().filter(|f| f.has_tag_name("field")) {
                let number = |tag| {
                    field
                        .children()
                        .find(|c| c.has_tag_name(tag))
                        .unwrap()
                        .text()
                        .unwrap()
                        .parse::<u32>()
                        .unwrap()
                };
                let width = number("bitWidth");
                svd_mask |= (((1u64 << width) - 1) << number("bitOffset")) as u32;
            }
            if off <= 0x50
                && !register
                    .children()
                    .find(|c| c.has_tag_name("name"))
                    .unwrap()
                    .text()
                    .unwrap()
                    .ends_with("_Input")
            {
                assert_eq!(
                    timer.writable_mask(off) & !svd_mask,
                    0,
                    "{name} mask offset {off:#x}"
                );
            }
        }
    }
}

#[test]
fn tim6_update_irq_uses_doubled_pclk() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 4).unwrap();
    b.write32(&(), RCC + 8, 4 << 12).unwrap();
    b.write32(&(), TIM6 + 0x28, 1).unwrap();
    b.write32(&(), TIM6 + 0x2c, 3).unwrap();
    b.write32(&(), TIM6 + 0x14, 1).unwrap();
    b.write32(&(), TIM6 + 0x10, 0).unwrap();
    b.write32(&(), TIM6 + 0x0c, 1).unwrap();
    b.write32(&(), TIM6, 1).unwrap();
    assert_eq!(b.next_event(), Some(Tick(8)));
    b.set_tick(Tick(8));
    assert_ne!(b.read32(&(), TIM6 + 0x10).unwrap() & 1, 0);
    assert!(b.timer_irq_lines()[4]);
}

#[test]
fn basic_timer_has_no_capture_compare_registers() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 4).unwrap();
    b.write32(&(), TIM6 + 0x34, 0xffff).unwrap();
    assert_eq!(b.read32(&(), TIM6 + 0x34).unwrap(), 0);
    b.write32(&(), TIM6 + 0x18, 1 << 16).unwrap();
    assert_eq!(b.read32(&(), TIM6 + 0x18).unwrap(), 0);
}

#[test]
fn unsupported_g0_timer_modes_halt() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 1).unwrap();
    b.write32(&(), 0x4000_0400 + 0x68, 2).unwrap();
    assert!(b.halt_reason().unwrap().contains("input selection"));
}

#[test]
fn tim6_one_pulse_stops_after_update() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 4).unwrap();
    b.write32(&(), TIM6 + 0x2c, 3).unwrap();
    b.write32(&(), TIM6 + 0x0c, 1).unwrap();
    b.write32(&(), TIM6, 1 | 1 << 3).unwrap();
    assert_eq!(b.next_event(), Some(Tick(4)));
    b.set_tick(Tick(4));
    assert_eq!(b.read32(&(), TIM6).unwrap() & 1, 0);
    assert_eq!(b.next_event(), None);
}

#[test]
fn tim3_pwm_drives_pa6_edges() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x34, 1).unwrap();
    b.write32(&(), RCC + 0x3c, 1 << 1).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 24).unwrap();
    b.write32(&(), 0x5000_0000, 2 << 12).unwrap();
    let tim = 0x4000_0400;
    b.write32(&(), tim + 0x2c, 3).unwrap();
    b.write32(&(), tim + 0x34, 2).unwrap();
    b.write32(&(), tim + 0x18, 6 << 4).unwrap();
    b.write32(&(), tim + 0x20, 1).unwrap();
    b.write32(&(), tim, 1).unwrap();
    let mut levels = Vec::new();
    for tick in 0..9 {
        b.set_tick(Tick(tick));
        levels.push(b.read32(&(), 0x5000_0010).unwrap() & (1 << 6) != 0);
    }
    assert_eq!(
        levels,
        [true, true, false, false, true, true, false, false, true]
    );
}

#[test]
fn tim3_capture_samples_pa6_pad() {
    use mimop_stm32g071::gpio::PortId;
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x34, 1).unwrap();
    b.write32(&(), RCC + 0x3c, 1 << 1).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 24).unwrap();
    b.write32(&(), 0x5000_0000, 2 << 12).unwrap();
    let tim = 0x4000_0400;
    b.write32(&(), tim + 0x18, 1).unwrap();
    b.write32(&(), tim + 0x20, 1).unwrap();
    b.write32(&(), tim + 0x2c, 20).unwrap();
    b.write32(&(), tim, 1).unwrap();
    b.set_external(PortId::A, 6, Some(false));
    b.set_tick(Tick(3));
    b.set_external(PortId::A, 6, Some(true));
    assert_ne!(b.read32(&(), tim + 0x10).unwrap() & 2, 0);
    assert_eq!(b.read32(&(), tim + 0x34).unwrap(), 3);
}

// RM0444 §21.4.7. Combined modes use the other channel's uncombined OCREF.
#[test]
fn combined_pwm_switches_on_both_compares() {
    use mimop_stm32g071::tim::reg;
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    for (r, v) in [
        (reg::ARR, 10),
        (reg::CCR1, 2),
        (reg::CCR2, 7),
        (reg::CCMR1, 0x0101_5040),
        (reg::CCER, 1),
        (reg::BDTR, 0x8000),
        (reg::CR1, 1),
    ] {
        assert_eq!(t.write(r, v, !0, Tick(0)), None);
    }
    for (tick, expected) in [(0, true), (2, false), (7, true)] {
        t.sync(Tick(tick));
        assert_eq!(t.output(0), Some(expected));
        if tick == 2 {
            assert_eq!(
                t.output_deadline(&[true, false, false, false]),
                Some(Tick(7))
            );
        }
    }
}

// RM0444 §26.4.15, Table 144. PB5 and PB7 supply IN1 and IN2.
#[test]
fn lptim_encoder_counts_quadrature_from_pads() {
    use mimop_stm32g071::gpio::PortId;
    let mut b = Stm32g071Bus::new(None);
    let t = 0x4000_7c00;
    for (a, v) in [
        (RCC + 0x34, 2),
        (RCC + 0x3c, 1 << 31),
        (0x5000_0420, 0x5050_0000),
        (0x5000_0400, 0x8800),
        (t + 12, (1 << 24) | 4),
        (t + 16, 1),
        (t + 24, 31),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b.set_tick(Tick(10));
    b.write32(&(), t + 16, 5).unwrap();
    for (i, pin) in [5, 7, 5, 7].into_iter().enumerate() {
        b.set_tick(Tick(20 + 10 * i as u64));
        b.set_external(PortId::B, pin, Some(i < 2));
    }
    assert_eq!(b.read32(&(), t + 28), Ok(4));
}

// RM0444 §22, TIM1_EGR.B2G and TIM1_SR.B2IF share the break vector.
#[test]
fn software_break_two_clears_moe_and_asserts_bie() {
    use mimop_stm32g071::tim::reg;
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    for (off, v) in [(reg::BDTR, 0x8000), (reg::DIER, 128), (reg::EGR, 256)] {
        assert_eq!(t.write(off, v, !0, Tick(0)), None);
    }
    assert!(t.break_irq());
    assert_eq!(t.peek(reg::BDTR) & 0x8000, 0);
    assert_eq!(t.peek(reg::SR), 256);
}

// RM0444 §25.5.3, combined reset and trigger. DS12232 GPIOA AF5 routes TIM15_CH1.
#[test]
fn tim15_combined_trigger_starts_and_restarts_from_pa2() {
    use mimop_stm32g071::{gpio::PortId, tim::reg};
    let mut b = Stm32g071Bus::new(None);
    let t = TimId::Fifteen.base();
    for (a, v) in [
        (RCC + 0x34, 1),
        (RCC + 0x40, 1 << 16 | 1 << 11),
        (TimId::One.base() + reg::SMCR, 7),
        (TimId::One.base() + reg::CR1, 1),
        (0x50000020, 5 << 8),
        (0x50000000, 2 << 4),
        (t + reg::ARR, 100),
        (t + reg::SMCR, 0x10050),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    for (count, tick) in [(1, 4), (2, 18)] {
        b.set_external(PortId::A, 2, Some(false));
        b.set_tick(Tick(tick));
        b.set_external(PortId::A, 2, Some(true));
        assert_eq!(b.read32(&(), t + reg::CNT), Ok(0));
        assert_eq!(b.read32(&(), TimId::One.base() + reg::CNT), Ok(count));
        b.set_tick(Tick(tick + 5));
        assert_eq!(b.read32(&(), t + reg::CNT), Ok(5));
    }
}

// RM0444 §26.4.3. Only LPTIM2 can source trigger 5 from TAMP_TRG3.
#[test]
fn lptim1_comp3_trigger_can_be_selected() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 31).unwrap();
    b.write32(&(), 0x4000_7c0c, (5 << 13) | (1 << 17)).unwrap();
    assert_eq!(b.halt_reason(), None);
    assert_eq!(b.read32(&(), 0x4000_7c0c), Ok((5 << 13) | (1 << 17)));
}

// RM0444 §§22.4.1, 22.4 TIMx_CNT and 23.4.1. UIFCPY overlays reads only.
#[test]
fn uifremap_preserves_counter_and_matches_stepping_after_restore() {
    use mimop::state::SaveState;
    use mimop_stm32g071::system::Stm32g071System;
    let mut s = Stm32g071System::new(None);
    s.bus_mut().load_flash(0, &[254, 231]);
    s.cpu_mut().pc = 0x0800_0000;
    s.cpu_write32(RCC + 0x3c, 17).unwrap();
    let tim = 0x4000_0000;
    s.cpu_write32(tim, 0x800).unwrap();
    s.cpu_write32(tim + 0x24, 0x8000_1234).unwrap();
    assert_eq!(s.cpu_read32(tim + 0x24), Ok(0x1234));
    s.cpu_write32(tim, 0).unwrap();
    assert_eq!(s.cpu_read32(tim + 0x24), Ok(0x8000_1234));
    s.cpu_write32(TIM6 + 0x2c, 36).unwrap();
    s.cpu_write32(TIM6, 0x801).unwrap();
    s.run_until(Tick(13));
    let mut fast = Stm32g071System::new(None);
    fast.bus_mut().load_flash(0, &[254, 231]);
    fast.restore_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 17u32;
    for _ in 0..100 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let start = s.current_tick().0;
        for _ in 0..1 + (seed >> 26) {
            assert!(s.step_one());
        }
        let end = s.current_tick();
        fast.run_until(end);
        let expected = (end.0 % 37) as u32 | (u32::from(start / 37 != end.0 / 37) << 31);
        for sys in [&mut s, &mut fast] {
            assert_eq!(sys.cpu_read32(TIM6 + 0x24), Ok(expected));
            sys.cpu_write32(TIM6 + 0x10, 0).unwrap();
        }
    }
}

// RM0444 §21.4 TIM1_CCR5.GC5C1 masks the channel reference before polarity.
#[test]
fn grouped_pwm_observes_compare_five_and_six() {
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    for (r, v) in [
        (44, 9),
        (52, 8),
        (24, 0x60),
        (32, 1),
        (68, 0x8000),
        (0x54, 0x6060),
        (0x58, 1 << 29 | 3),
        (0x5c, 5),
        (0, 1),
    ] {
        assert_eq!(t.write(r, v, !0, Tick(0)), None);
    }
    assert_eq!(t.output(0), Some(true));
    assert_eq!(
        t.output_deadline(&[true, false, false, false]),
        Some(Tick(3))
    );
    t.sync(Tick(3));
    assert_eq!(t.output(0), Some(false));
    assert_eq!(t.peek(16) >> 16, 1);
    t.sync(Tick(5));
    assert_eq!(t.peek(16) >> 16, 3);
    t.sync(Tick(10));
    assert_eq!(t.output(0), Some(true));
}

// RM0444 TIM1_AF1/AF2 BKINE, BK2INP and TIM1_SR B2IF.
#[test]
fn alternate_break_input_enable_polarity_and_lock() {
    use mimop_stm32g071::tim::reg::*;
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    assert_eq!(t.peek(0x60), 1);
    assert_eq!(t.peek(0x64), 1);
    for (off, v) in [
        (0x60, 2),
        (0x64, 0x201),
        (DIER, 128),
        (BDTR, 0x0100_9100),
        (0x64, 0),
    ] {
        assert_eq!(t.write(off, v, !0, Tick(0)), None);
    }
    assert_eq!(t.peek(0x64), 0x201);
    assert!(!t.sample_aux(1, false, Tick(1)));
    assert!(!t.sample_aux(2, false, Tick(2)));
    assert!(t.sample_aux(2, true, Tick(3)));
    assert_eq!(t.peek(SR), 256);
    assert_eq!(t.peek(BDTR) & 0x8000, 0);
    assert!(t.break_irq());
}

// RM0444 table 117 and figure 148. BG must latch PA6 low even after BIF clears.
#[test]
fn bidirectional_break_requires_disarm_to_release_open_drain() {
    let mut b = Stm32g071Bus::new(None);
    let t = TimId::One.base();
    let a = 0x5000_0000;
    let bd = (1 << 28) | (1 << 12);
    for (addr, v) in [
        (RCC + 0x34, 1),
        (RCC + 0x40, 1 << 11),
        (a + 4, 64),
        (a + 12, 1 << 12),
        (a + 32, 2 << 24),
        (a, 2 << 12),
        (t + 68, bd | 0x8000),
    ] {
        b.write32(&(), addr, v).unwrap();
    }
    assert_ne!(b.read32(&(), a + 16).unwrap() & 64, 0);
    b.write32(&(), t + 20, 128).unwrap();
    b.write32(&(), t + 16, 0).unwrap();
    assert_eq!(b.read32(&(), a + 16).unwrap() & 64, 0);
    b.write32(&(), t + 68, bd | 1 << 26).unwrap();
    assert_ne!(b.read32(&(), a + 16).unwrap() & 64, 0);
    assert_eq!(b.read32(&(), t + 68), Ok(bd));
    assert_eq!(b.halt_reason(), None);
}

// RM0444 §22.4.20, LOCK. The notes of CC5P, OIS5 and ETRSEL refer to it too.
#[test]
fn lock_levels_protect_channels_five_and_six_and_the_etr_source() {
    use mimop::time::Tick;
    use mimop_stm32g071::tim::{Tim, TimId, reg::*};
    let attempt = |level: u32| {
        let mut t = Tim::new(TimId::One);
        t.set_clock(true, 1, Tick(0));
        t.write(BDTR, level << 8, !0, Tick(0));
        for (offset, value) in [
            (CR2, 5 << 16),
            (CCER, 0x22 << 16),
            (0x60, 1 << 14),
            (0x54, 0x6868),
        ] {
            assert_eq!(t.write(offset, value, !0, Tick(0)), None);
        }
        [CR2, CCER, 0x60, 0x54].map(|offset| t.peek(offset))
    };
    assert_eq!(attempt(0), [5 << 16, 0x22 << 16, 1 << 14, 0x6868]);
    assert_eq!(attempt(1), [0, 0x22 << 16, 1, 0x6868]);
    assert_eq!(attempt(2), [0, 0, 1, 0x6868]);
    assert_eq!(attempt(3), [0, 0, 1, 0]);
}

// RM0444 §22.4.21. DBA counts registers from CR1, so a burst also loads the
// registers behind DMAR.
#[test]
fn dma_burst_loads_the_registers_behind_dmar() {
    let mut s = common::program(&[0xe7fe]);
    let tim = 0x4001_2c00;
    let values = [0x6868, 20, 30, 1 << 14 | 1, 1 << 9, 1];
    for (a, v) in [
        (0x4002_1038, 1),
        (0x4002_1040, 1 << 11),
        (0x4002_0800, u32::from(mimop_stm32g071::dma_map::TIM1_UP)),
        (0x4002_000c, 6),
        (0x4002_0010, tim + 0x4c),
        (0x4002_0014, 0x2000_0100),
        (0x4002_0008, 0xa91),
        (tim + 0x48, 21 | 5 << 8),
        (tim + 0x0c, 1 << 8),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for (i, v) in values.into_iter().enumerate() {
        s.cpu_write32(0x2000_0100 + 4 * i as u32, v).unwrap();
    }
    s.cpu_write32(tim + 0x14, 1).unwrap();
    s.run_until(mimop::time::Tick(32));
    for (i, v) in values.into_iter().enumerate() {
        assert_eq!(s.cpu_read32(tim + 0x54 + 4 * i as u32), Ok(v), "{i}");
    }
}
