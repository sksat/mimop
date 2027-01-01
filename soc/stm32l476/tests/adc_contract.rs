use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32l476::{bus::Stm32l476Bus, memory_map::*};
const A: u32 = ADC1_BASE;
const CCR: u32 = ADC_COMMON_BASE + 8;
const REG: u32 = 1 << 28;
fn write(b: &mut Stm32l476Bus, a: u32, v: u32) {
    b.write32(&(), a, v).unwrap();
    assert_eq!(b.take_unsupported(), None, "{a:x}");
}
fn powered(a: u32) -> Stm32l476Bus {
    let mut b = Stm32l476Bus::new(false);
    write(&mut b, RCC_BASE + 0x4c, 1 << 13);
    assert_eq!(b.read32(&(), a + 8), Ok(1 << 29));
    write(&mut b, CCR, 1 << 16);
    write(&mut b, a + 8, 0);
    write(&mut b, a + 8, REG);
    assert_eq!(b.next_event(), Some(Tick(80)));
    b.sync(Tick(80));
    b
}
fn ready(a: u32) -> Stm32l476Bus {
    let mut b = powered(a);
    write(&mut b, a + 8, REG | 1);
    b.sync(Tick(84));
    assert_eq!(b.read32(&(), a), Ok(1));
    b
}
#[test]
fn engineering_words() {
    let mut b = Stm32l476Bus::new(false);
    for (a, v) in [
        (0x1fff75a8, 1035),
        (0x1fff75aa, 1654),
        (0x1fff75ca, 1308),
        (0x1fff75e0, 1024),
    ] {
        assert_eq!(b.read16(&(), a), Ok(v));
        assert!(b.write16(&(), a, 0).is_err());
    }
    for i in 0..3 {
        assert_ne!(b.read32(&(), 0x1fff7590 + i * 4).unwrap(), 0);
    }
    assert!(b.read16(&(), 0x1fff75ac).is_err());
}
#[test]
fn calibration_sequence_and_overrun() {
    let mut b = powered(A);
    write(&mut b, A + 8, REG | 1 << 31);
    b.sync(Tick(195));
    assert_ne!(b.read32(&(), A + 8).unwrap() >> 31, 0);
    b.sync(Tick(196));
    assert_eq!(b.read32(&(), A + 0xb4), Ok(64));
    write(&mut b, A + 8, REG | 1);
    b.sync(Tick(200));
    write(&mut b, CCR, 1 << 16 | 7 << 22);
    write(&mut b, A + 0x30, 2 | 17 << 12 | 18 << 18);
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(203));
    assert_eq!(b.read32(&(), A), Ok(3));
    b.sync(Tick(215));
    assert_eq!(b.read32(&(), A + 64), Ok(1504));
    b.sync(Tick(245));
    assert_eq!(b.read32(&(), ADC_COMMON_BASE), Ok(31));
    assert_eq!(b.read32(&(), A + 64), Ok(941));
    assert_eq!(b.read32(&(), A), Ok(27));
    write(&mut b, A + 8, REG | 3);
    assert_eq!(b.read32(&(), A + 8), Ok(REG));
    write(&mut b, A, 31);
    assert_eq!(b.read32(&(), A), Ok(0));
}
#[test]
fn dma_routes() {
    for (i, a) in [A, ADC2_BASE, ADC3_BASE].into_iter().enumerate() {
        for (d, ch) in [(DMA1_BASE, i), (DMA2_BASE, i + 2)] {
            let mut b = ready(a);
            let c = d + 8 + 20 * ch as u32;
            for (addr, v) in [
                (RCC_BASE + 0x48, 3),
                (c + 4, 1),
                (c + 8, a + 64),
                (c + 12, SRAM_BASE),
                (c, 0x501),
                (a + 12, 1),
                (a + 48, 64),
                (a + 8, REG | 5),
            ] {
                write(&mut b, addr, v);
            }
            b.sync(Tick(101));
            assert_eq!(b.read32(&(), c + 4), Ok(0));
            assert_eq!(b.read32(&(), a), Ok(11));
        }
    }
}
#[test]
fn dual_mode_requires_explicit_support() {
    let mut b = ready(A);
    write(&mut b, A + 48, 64);
    write(&mut b, CCR, 1 | 1 << 16);
    b.write32(&(), A + 8, REG | 5).unwrap();
    assert!(b.take_unsupported().is_some());
}

#[test]
fn shared_pllm_fractional_r_clock_crosses_all_sixteen_ranks() {
    for (sel, on, off) in [(1, 26, 16), (2, 28, 20)] {
        let mut b = ready(A);
        for (addr, value) in [
            (RCC_BASE + 12, 2 | 2 << 4),
            (RCC_BASE + off, 16 << 8 | 7 << 24),
            (RCC_BASE, 0x163 | 1 << on),
            (RCC_BASE + 0x88, sel << 28),
            (CCR, 0),
            (A + 48, 0x0104104f),
            (A + 52, 0x01041041),
            (A + 56, 0x01041041),
            (A + 60, 0x41),
        ] {
            write(&mut b, addr, value);
        }
        b.sync(Tick(124));
        write(&mut b, A + 8, REG | 5);
        // HSI16 / 3 * 16 / 8 yields exactly 240 ADC clocks in 90 HCLK ticks.
        b.sync(Tick(213));
        assert_eq!(b.read32(&(), A).unwrap() & 8, 0);
        b.sync(Tick(214));
        assert_eq!(b.read32(&(), A).unwrap() & 8, 8);
    }
}

#[test]
fn regulator_violations_and_missing_clocks() {
    let mut b = Stm32l476Bus::new(false);
    write(&mut b, RCC_BASE + 0x4c, 8192);
    b.write32(&(), A + 8, REG | 1 << 29).unwrap();
    assert!(b.take_unsupported().unwrap().contains("DEEPPWD"));
    write(&mut b, A + 8, REG);
    b.sync(Tick(79));
    for cmd in [1, 1 << 31] {
        b.write32(&(), A + 8, REG | cmd).unwrap();
        assert!(b.take_unsupported().unwrap().contains("regulator"));
    }
    b.sync(Tick(80));
    b.write32(&(), A + 8, REG | 1 << 31).unwrap();
    assert!(b.take_unsupported().unwrap().contains("clock"));
    write(&mut b, RCC_BASE + 8, 8 << 4);
    write(&mut b, CCR, 1 << 16);
    b.write32(&(), A + 8, REG | 1 << 31).unwrap();
    assert!(b.take_unsupported().unwrap().contains("prescaler"));
    write(&mut b, CCR, 2 << 16);
    write(&mut b, A + 8, REG | 3 << 30);
    b.sync(Tick(312));
    assert_eq!(b.read32(&(), A + 0xb4), Ok(64 << 16));
}

#[test]
fn continuous_dma_respects_one_shot_and_stop() {
    for circular in [false, true] {
        let mut b = ready(A);
        b.set_analog_input(1, Some(1650));
        let c = DMA1_BASE + 8;
        for (addr, value) in [
            (RCC_BASE + 0x48, 1),
            (c + 4, 1),
            (c + 8, A + 64),
            (c + 12, SRAM_BASE),
            (c, 0x521),
            (A + 48, 64),
            (A + 12, 0x2001 | u32::from(circular) << 1),
            (A + 8, REG | 5),
        ] {
            write(&mut b, addr, value);
        }
        b.sync(Tick(100));
        assert_eq!(b.read16(&(), SRAM_BASE), Ok(2048));
        b.set_analog_input(1, Some(3300));
        b.sync(Tick(115));
        assert_eq!(
            b.read16(&(), SRAM_BASE),
            Ok(if circular { 4095 } else { 2048 })
        );
        write(&mut b, A + 8, REG | 21);
        assert_eq!(b.read32(&(), A + 8), Ok(REG | 1));
        assert_eq!(b.next_event(), None);
    }
}

#[test]
fn overwrite_alignment_and_gate_reset() {
    let mut b = ready(A);
    b.set_analog_input(16, Some(3300));
    write(&mut b, A + 48, 1 | 1 << 6 | 16 << 12);
    write(&mut b, A + 12, 0x1038);
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(90));
    write(&mut b, RCC_BASE + 0x4c, 0);
    b.sync(Tick(190));
    assert_eq!(b.read32(&(), A + 8), Ok(0));
    write(&mut b, RCC_BASE + 0x4c, 8192);
    b.sync(Tick(202));
    assert_eq!(b.read32(&(), A), Ok(31));
    assert_eq!(b.read16(&(), A + 64), Ok(0xfc));
    write(&mut b, RCC_BASE + 0x2c, 8192);
    write(&mut b, RCC_BASE + 0x2c, 0);
    assert_eq!(b.read32(&(), A + 8), Ok(1 << 29));
    assert_eq!(b.read32(&(), CCR), Ok(0));
}

#[test]
fn clock_limit_and_unbonded_inputs_are_explicit() {
    let mut b = powered(A);
    for (addr, v) in [
        (RCC_BASE + 12, 1),
        (RCC_BASE + 16, 41 << 8 | 1 << 24),
        (RCC_BASE, 0x04000063),
        (RCC_BASE + 0x88, 1 << 28),
        (CCR, 0),
    ] {
        write(&mut b, addr, v);
    }
    b.sync(Tick(112));
    b.write32(&(), A + 8, REG | 1).unwrap();
    assert!(b.take_unsupported().unwrap().contains("80 MHz"));
    write(&mut b, CCR, 1 << 18);
    write(&mut b, A + 8, REG | 1);
    for (a, ch) in [(A, 0), (A, 17), (ADC3_BASE, 5), (ADC3_BASE, 0)] {
        let mut b = ready(a);
        write(&mut b, a + 48, ch << 6);
        b.write32(&(), a + 8, REG | 5).unwrap();
        assert!(b.take_unsupported().is_some());
    }
}

#[test]
fn injected_queue_and_discontinuous_timer_edges() {
    // RM0351 §§18.4.18–21. Only JEOS advances the queued context.
    let mut b = ready(A);
    write(&mut b, RCC_BASE + 0x60, 1 << 13);
    b.set_analog_input(1, Some(1650));
    b.set_analog_input(2, Some(3300));
    write(&mut b, A + 12, 1 << 21 | 1 << 20);
    let first = 1 | 9 << 2 | 1 << 6 | 1 << 8 | 2 << 14;
    let second = 9 << 2 | 1 << 6 | 2 << 8;
    for v in [first, second, first] {
        write(&mut b, A + 0x4c, v);
    }
    assert_ne!(b.read32(&(), A).unwrap() & 1024, 0);
    write(&mut b, A, 1024);
    write(&mut b, A + 8, REG | 9);
    for (t, context, flags, off, data) in [
        (99, first, 32, 0x80, 2048),
        (114, second, 96, 0x84, 4095),
        (129, 0, 96, 0x80, 4095),
    ] {
        write(&mut b, TIM8_BASE + 20, 1);
        b.sync(Tick(t));
        assert_eq!(b.read32(&(), A + 0x4c), Ok(context));
        assert_eq!(b.read32(&(), A).unwrap() & 96, flags);
        assert_eq!(b.read32(&(), A + off), Ok(data));
        assert_eq!(b.read32(&(), A).unwrap() & 32, 0);
        write(&mut b, A, 96);
    }
}

#[test]
fn injected_preemption_and_automatic_injection() {
    // RM0351 §18.4.19. An interrupted regular rank restarts sampling.
    for auto in [false, true] {
        let mut b = ready(A);
        write(&mut b, A + 12, 1 << 31 | u32::from(auto) << 25);
        b.set_analog_input(1, Some(1650));
        b.set_analog_input(2, Some(3300));
        write(&mut b, A + 48, 64);
        write(&mut b, A + 0x4c, 2 << 8);
        write(&mut b, A + 8, REG | 5);
        if !auto {
            b.sync(Tick(91));
            write(&mut b, A + 8, REG | 13);
            b.set_analog_input(1, Some(0));
        }
        b.sync(Tick(if auto { 99 } else { 106 }));
        assert_eq!(b.read32(&(), A).unwrap() & 108, if auto { 12 } else { 96 });
        b.sync(Tick(if auto { 114 } else { 121 }));
        assert_eq!(b.read32(&(), A + 64), Ok(if auto { 2048 } else { 0 }));
        assert_eq!(b.read32(&(), A + 0x80), Ok(4095));
        assert_eq!(b.next_event(), None);
    }
}

#[test]
fn tim8_master_fans_out_to_two_converters() {
    let mut b = ready(A);
    write(&mut b, RCC_BASE + 0x60, 1 << 13);
    write(&mut b, ADC2_BASE + 8, 0);
    write(&mut b, ADC2_BASE + 8, REG);
    b.sync(Tick(164));
    write(&mut b, ADC2_BASE + 8, REG | 1);
    b.sync(Tick(168));
    for base in [A, ADC2_BASE] {
        write(&mut b, base + 48, 64);
        write(&mut b, base + 12, 1 << 10 | 7 << 6);
        write(&mut b, base + 8, REG | 5);
    }
    write(&mut b, TIM8_BASE + 20, 1);
    b.sync(Tick(183));
    for base in [A, ADC2_BASE] {
        assert_eq!(b.read32(&(), base).unwrap() & 4, 4);
    }
}

#[test]
fn gated_adc_does_not_replay_past_updates() {
    let mut b = ready(A);
    write(&mut b, RCC_BASE + 0x58, 2);
    write(&mut b, A + 48, 64);
    write(&mut b, A + 12, 1 << 10 | 4 << 6);
    write(&mut b, A + 8, REG | 5);
    write(&mut b, TIM3_BASE + 44, 99);
    write(&mut b, TIM3_BASE + 4, 32);
    write(&mut b, TIM3_BASE, 1);
    write(&mut b, RCC_BASE + 0x4c, 0);
    b.set_now(Tick(310));
    write(&mut b, RCC_BASE + 0x4c, 1 << 13);
    assert_eq!(b.next_event(), Some(Tick(384)));
}

// RM0351 §18.4.18. Both advanced timers have a second master output.
#[test]
fn trgo2_is_an_armed_external_source() {
    for sel in [8, 10] {
        let mut b = ready(A);
        write(&mut b, A + 48, 64);
        write(&mut b, A + 12, 1 << 10 | sel << 6);
        write(&mut b, A + 8, REG | 5);
        b.sync(Tick(101));
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(b.read32(&(), A + 8).unwrap() & 4, 4);
    }
}

// RM0351 §§18.4.7, 18.4.29, tables 114 and 116–118.
#[test]
fn differential_offset_and_windows_use_distinct_codes() {
    for (positive, negative, raw) in [(3300, 0, 4095u32), (0, 3300, 0), (1650, 1650, 2048)] {
        let mut b = powered(A);
        b.set_analog_input(1, Some(positive));
        b.set_analog_input(2, Some(negative));
        for (off, v) in [
            (0xb0, 2),
            (48, 64),
            (12, 1 << 23 | 1 << 22 | 1 << 26),
            (32, 2048 << 16 | 2048),
            (36, 127 << 16),
            (40, 255 << 16 | 129),
            (0xa0, 2),
            (0xa4, 2),
            (0x60, 1 << 31 | 1 << 26 | 2049),
            (8, REG | 1),
        ] {
            write(&mut b, A + off, v);
        }
        b.sync(Tick(84));
        write(&mut b, A + 8, REG | 5);
        b.sync(Tick(99));
        assert_eq!(b.read32(&(), A + 64), Ok(raw.wrapping_sub(2049) & 65535));
        let flags = match raw {
            0 => 0x280,
            2048 => 0x300,
            _ => 0x180,
        };
        assert_eq!(b.read32(&(), A).unwrap() & 0x380, flags);
    }
}

// RM0351 §18.4.30. Each sample is taken separately, with one EOC for the sum.
#[test]
fn oversampling_ignores_alignment_and_offsets() {
    for triggered in [false, true] {
        let mut b = ready(A);
        write(&mut b, A + 48, 64);
        write(&mut b, A + 12, 32);
        write(&mut b, A + 16, 1 | u32::from(triggered) << 9);
        write(&mut b, A + 0x60, 1 << 31 | 1 << 26 | 12);
        b.set_analog_input(1, Some(1650));
        write(&mut b, A + 8, REG | 5);
        b.sync(Tick(99));
        assert_eq!(b.read32(&(), A).unwrap() & 12, 0);
        b.set_analog_input(1, Some(3300));
        if triggered {
            write(&mut b, A + 8, REG | 5);
        }
        b.sync(Tick(114));
        assert_eq!(b.read32(&(), A).unwrap() & 12, 12);
        assert_eq!(b.read32(&(), A + 64), Ok(6143));
    }
}

// RM0351 §18.4.20 and ADC_CFGR.AUTDLY. Only DR consumption releases the next rank.
#[test]
fn discontinuous_tail_and_auto_delay() {
    let mut b = ready(A);
    write(&mut b, A + 48, 2 | 1 << 6 | 2 << 12 | 3 << 18);
    write(&mut b, A + 12, 1 << 14 | 1 << 16 | 1 << 17);
    b.set_analog_input(1, Some(3300));
    b.set_analog_input(2, Some(1650));
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(130));
    assert_eq!(b.read32(&(), A + 64), Ok(4095));
    b.sync(Tick(145));
    assert_eq!(b.read32(&(), A + 64), Ok(2048));
    assert_eq!(b.next_event(), None);
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(160));
    assert_eq!(b.read32(&(), A).unwrap() & 12, 12);
    assert_eq!(b.read32(&(), A + 64), Ok(0));
}

mod common;

// RM0351 §18.4.30. Retain both the incomplete sum and the current sampling phase.
#[test]
fn restore_during_oversampling() {
    use mimop::state::SaveState;
    let mut seed = 3853u32;
    for _ in 0..6 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut s = common::program(&[0xe7fe]);
        for (addr, v) in [
            (RCC_BASE + 0x4c, 8192),
            (CCR, 1 << 16),
            (A + 8, 0),
            (A + 8, REG),
        ] {
            s.cpu_write32(addr, v).unwrap();
        }
        s.run_until(Tick(80));
        s.cpu_write32(A + 8, REG | 1).unwrap();
        s.run_until(Tick(84));
        s.bus_mut().set_analog_input(1, Some(1650));
        for (off, v) in [(48, 64), (16, 5), (8, REG | 5)] {
            s.cpu_write32(A + off, v).unwrap();
        }
        s.run_until(Tick(100 + u64::from(seed % 43)));
        let mut slow = s.fork().unwrap();
        s.run_until(Tick(145));
        while slow.current_tick() < Tick(145) {
            assert!(slow.step_one());
        }
        assert_eq!(s.save_state().unwrap(), slow.save_state().unwrap());
        assert_eq!(s.cpu_read32(A + 64).unwrap(), 8192);
    }
}

// RM0351 §21.1 and DS10198 figure 16. LQFP64 pin 13 is VDDA/VREF+.
#[test]
fn shared_reference_pin_prevents_buffer_enable() {
    let mut b = ready(A);
    write(&mut b, RCC_BASE + 0x60, 1);
    assert_eq!(b.read32(&(), VREFBUF_BASE), Ok(2));
    b.write32(&(), VREFBUF_BASE, 1).unwrap();
    assert!(b.take_unsupported().is_some_and(|msg| msg.contains("VDDA")));
}

// RM0351 §18, ADC_CCR.VBATEN. The board voltage precedes the divider.
#[test]
fn configurable_battery() {
    let mut b = powered(A);
    b.set_analog_input(252, Some(1980));
    write(&mut b, CCR, 1 << 16 | 1 << 24);
    write(&mut b, A + 0x30, 18 << 6);
    write(&mut b, A + 8, REG | 1);
    b.sync(Tick(84));
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(110));
    assert_eq!(b.read32(&(), A + 64), Ok(819));
}

// RM0351 §19.4. Dual holding registers share storage. SWTRIG transfers in one PCLK.
#[test]
fn dual_dac_software_and_direct_timing() {
    let mut b = Stm32l476Bus::new(false);
    const D: u32 = 0x40007400;
    b.write32(&(), RCC_BASE + 0x58, 1 << 29).unwrap();
    b.write32(&(), D, 61 | 1 << 16).unwrap();
    b.write32(&(), D + 32, 0x4560123).unwrap();
    assert_eq!(b.read32(&(), D + 8).unwrap(), 0x123);
    assert_eq!(b.read32(&(), D + 48).unwrap(), 0);
    b.sync(Tick(1));
    assert_eq!(b.read32(&(), D + 48).unwrap(), 0x456);
    b.write32(&(), D + 4, 1).unwrap();
    assert_eq!(b.read32(&(), D + 44).unwrap(), 0);
    b.sync(Tick(2));
    assert_eq!(b.read32(&(), D + 44).unwrap(), 0x123);
}

// RM0351 §18.4, dual regular simultaneous mode.
#[test]
fn regular_dual_common_data() {
    let mut b = powered(A);
    b.set_analog_input(1, Some(660));
    b.set_analog_input(2, Some(1320));
    write(&mut b, A + 0x108, 0);
    write(&mut b, A + 0x108, REG);
    b.sync(Tick(160));
    write(&mut b, CCR, 1 << 16 | 6);
    for (unit, ch) in [(A, 1), (A + 256, 2)] {
        write(&mut b, unit + 48, ch << 6);
        write(&mut b, unit + 8, REG | 1);
    }
    b.sync(Tick(164));
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(179));
    assert_eq!(b.read32(&(), CCR + 4), Ok(819 | 1638 << 16));
}

// RM0351 Table 122, minimum interleaving delay.
#[test]
fn interleaved_slave_starts_after_master_sampling() {
    let mut b = powered(A);
    b.set_analog_input(1, Some(660));
    b.set_analog_input(2, Some(1320));
    write(&mut b, A + 0x108, 0);
    write(&mut b, A + 0x108, REG);
    b.sync(Tick(160));
    write(&mut b, CCR, 1 << 16 | 7);
    for (unit, ch) in [(A, 1), (A + 256, 2)] {
        write(&mut b, unit + 48, ch << 6);
        write(&mut b, unit + 8, REG | 1);
    }
    b.sync(Tick(164));
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(182));
    assert_eq!(b.read32(&(), CCR + 4), Ok(819));
    b.sync(Tick(183));
    assert_eq!(b.read32(&(), CCR + 4), Ok(819 | 1638 << 16));
}

// RM0351 §§19.4.4–6, DS10198 table 16. PA4 is DAC1_OUT1 and ADC12_IN9.
#[test]
fn dac_drives_adc_pad_and_pending_value_survives_wfi() {
    use mimop::state::SaveState;
    let mut seed = 5137u32;
    const D: u32 = 0x40007400;
    for _ in 0..4 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut s = common::program(&[0xbf30, 0xe7fe]);
        for (a, v) in [(RCC_BASE + 0x58, 1 << 29), (D, 1), (D + 8, seed & 4095)] {
            s.cpu_write32(a, v).unwrap();
        }
        let mut slow = s.fork().unwrap();
        s.run_until(Tick(8));
        while slow.current_tick() < Tick(8) {
            assert!(slow.step_one());
        }
        assert_eq!(s.save_state().unwrap(), slow.save_state().unwrap());
        assert_eq!(s.cpu_read32(D + 44).unwrap(), seed & 4095);
    }
    let mut b = ready(A);
    b.set_analog_input(9, Some(0));
    write(&mut b, RCC_BASE + 0x58, 1 << 29);
    write(&mut b, D, 1);
    write(&mut b, D + 8, 4095);
    b.sync(Tick(85));
    write(&mut b, A + 48, 9 << 6);
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(100));
    assert_eq!(b.read32(&(), A + 64), Ok(4095));
}

// RM0351 figure 157, §22.6.1 and DS10198 comparator characteristics.
#[test]
fn comparator_locks_mux_but_keeps_tracking_pc5() {
    let mut b = Stm32l476Bus::new(false);
    write(&mut b, RCC_BASE + 0x60, 1);
    write(&mut b, EXTI_BASE, 1 << 21);
    write(&mut b, EXTI_BASE + 8, 1 << 21);
    b.set_analog_input(251, Some(1200));
    write(&mut b, COMP_BASE, 1 | 1 << 4 | 2 << 16 | 3 << 22 | 1 << 31);
    write(&mut b, COMP_BASE, 0);
    for (mv, on) in [(599, false), (601, true), (586, true), (584, false)] {
        b.set_analog_input(14, Some(mv));
        assert_eq!(b.read32(&(), COMP_BASE).unwrap() & 1 << 30 != 0, on);
    }
    assert!(b.exti_irq(64));
}

// RM0351 §23.5.1, table 154. PA0 feeds OPAMP1, whose output drives PA3.
#[test]
fn opamp1_drives_adc1_in8() {
    for (cfg, code) in [(13, 819), (0x219, 3276), (0x239, 4095)] {
        let mut b = ready(A);
        b.set_analog_input(5, Some(660));
        write(&mut b, RCC_BASE + 0x58, 1 << 30);
        write(&mut b, OPAMP_BASE, 1 << 31 | cfg);
        write(&mut b, A + 48, 8 << 6);
        write(&mut b, A + 8, REG | 5);
        b.sync(Tick(99));
        assert_eq!(b.read32(&(), A + 64), Ok(code));
    }
}

// RM0351 §23.3.4. With OPAMODE = 0 an external network drives PA1 and closes the loop.
#[test]
fn opamp1_standalone_compares_its_pins() {
    for (minus, code) in [(659, 4095), (660, 2048), (661, 0)] {
        let mut b = ready(A);
        b.set_analog_input(5, Some(660));
        b.set_analog_input(6, Some(minus));
        write(&mut b, RCC_BASE + 0x58, 1 << 30);
        write(&mut b, OPAMP_BASE, 1 << 31 | 1);
        write(&mut b, A + 48, 8 << 6);
        write(&mut b, A + 8, REG | 5);
        b.sync(Tick(99));
        assert_eq!(b.read32(&(), A + 64), Ok(code));
        assert_eq!(b.take_unsupported(), None);
    }
}

// RM0351 §23.3.5. CALOUT rises for the N pair and falls for the P pair.
#[test]
fn opamp_calibration_finds_the_trim_code() {
    let mut b = ready(A);
    write(&mut b, RCC_BASE + 0x58, 1 << 30);
    for base in [OPAMP_BASE, OPAMP_BASE + 16] {
        for low_power in [0, 1] {
            let trim = base + 4 + 4 * low_power;
            assert_eq!(b.read32(&(), trim), Ok(0x1010));
            for pmos in [0, 1] {
                let csr = 0x5001 | pmos << 13 | low_power << 1;
                write(&mut b, base, csr);
                write(&mut b, trim, 0);
                assert_eq!(b.read32(&(), base), Ok(csr | pmos << 15));
                let code = (0..32)
                    .find(|code| {
                        write(&mut b, trim, code << (8 * pmos));
                        b.read32(&(), base) == Ok(csr | (1 - pmos) << 15)
                    })
                    .unwrap();
                assert_eq!(code, 16);
                // The factory code applies while USERTRIM is clear.
                write(&mut b, trim, 0);
                write(&mut b, base, csr & !0x4000);
                assert_eq!(b.read32(&(), base), Ok(csr & !0x4000 | (1 - pmos) << 15));
            }
            write(&mut b, trim, !0);
            assert_eq!(b.read32(&(), trim), Ok(0x1f1f));
        }
        write(&mut b, base, 0);
    }
    // §23.5.1: OPA_RANGE needs both amplifiers off.
    write(&mut b, OPAMP_BASE + 16, 1);
    write(&mut b, OPAMP_BASE, 1 << 31);
    assert_eq!(b.read32(&(), OPAMP_BASE), Ok(0));
    write(&mut b, RCC_BASE + 0x38, 1 << 30);
    write(&mut b, RCC_BASE + 0x38, 0);
    assert_eq!(b.read32(&(), OPAMP_BASE + 4), Ok(0x1010));
    assert_eq!(b.take_unsupported(), None);
}

// RM0351 §24.8. A snapshot preserves the integrator before the last input.
#[test]
fn dfsdm_parallel_restore() {
    use mimop::state::SaveState;
    let mut s = common::program(&[0xbf30, 0xe7fe]);
    const D: u32 = DFSDM1_BASE;
    for (a, v) in [
        (RCC_BASE + 0x60, 1 << 24),
        (D, 0x80002080),
        (D + 0x114, 3),
        (D + 0x100, 0x20001),
        (D + 16, 2),
        (D + 16, 3),
        (D + 16, 4),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    let bytes = s.save_state().unwrap();
    s.restore_state(&bytes).unwrap();
    s.cpu_write32(D + 16, 5).unwrap();
    assert_eq!(s.cpu_read32(D + 0x11c).unwrap(), 14 << 8);
}

// RM0351 §18.4. ADC2_IN18 is the internal DAC1_OUT2 connection.
#[test]
fn adc2_internal_dac() {
    let mut b = ready(ADC2_BASE);
    write(&mut b, RCC_BASE + 0x58, 1 << 29);
    write(&mut b, DAC_BASE + 0x3c, 3 << 16);
    write(&mut b, DAC_BASE, 1 << 16);
    write(&mut b, DAC_BASE + 0x14, 4095);
    b.sync(Tick(85));
    write(&mut b, ADC2_BASE + 48, 18 << 6);
    write(&mut b, ADC2_BASE + 8, REG | 5);
    b.sync(Tick(100));
    assert_eq!(b.read32(&(), ADC2_BASE + 64), Ok(4095));
}

// RM0351 table 46 and §24.6. DMA1 channel 4 consumes FLT0 regular data.
#[test]
fn dfsdm_dma() {
    let mut b = Stm32l476Bus::new(false);
    let d = DFSDM1_BASE;
    let c = DMA1_BASE + 68;
    for (a, v) in [
        (RCC_BASE + 0x48, 1),
        (RCC_BASE + 0x60, 1 << 24),
        (d, 0x80002080),
        (d + 0x100, 0x220001),
        (c + 4, 1),
        (c + 8, d + 0x11c),
        (c + 12, 0x20000000),
        (c, 0xa01),
        (d + 16, 42),
    ] {
        write(&mut b, a, v);
    }
    b.sync(Tick(2));
    assert_eq!(b.read32(&(), 0x20000000), Ok(42 << 8));
    assert_eq!(b.read32(&(), d + 0x108).unwrap() & 2, 0);
}

// RM0351 table 162. The high watchdog threshold routes to TIM1 break.
#[test]
fn dfsdm_break() {
    let mut b = Stm32l476Bus::new(false);
    let t = TIM1_BASE;
    let d = DFSDM1_BASE;
    for (a, v) in [
        (RCC_BASE + 0x60, 1 << 24 | 2048),
        (t + 0x60, 256),
        (t + 0x44, 0xb000),
        (d, 0x80002080),
        (d + 0x104, 1 << 16),
        (d + 0x120, 0x101),
        (d + 0x100, 0x20001),
        (d + 16, 2),
    ] {
        write(&mut b, a, v);
    }
    assert_eq!(b.read32(&(), t + 0x44).unwrap() & 0x8000, 0);
    assert_ne!(b.read32(&(), t + 0x10).unwrap() & 128, 0);
}

// RM0351 §18.4, alternate trigger mode.
#[test]
fn alternate_injected_triggers() {
    let mut b = powered(A);
    b.set_analog_input(1, Some(660));
    b.set_analog_input(2, Some(1320));
    write(&mut b, A + 0x108, 0);
    write(&mut b, A + 0x108, REG);
    b.sync(Tick(160));
    write(&mut b, CCR, 1 << 16 | 9);
    for (unit, ch) in [(A, 1), (A + 256, 2)] {
        write(&mut b, unit + 48, ch << 6);
        write(&mut b, unit + 8, REG | 1);
    }
    b.sync(Tick(164));
    write(&mut b, RCC_BASE + 0x60, 1 << 13);
    write(&mut b, A + 0x4c, 9 << 2 | 1 << 6 | 1 << 8);
    write(&mut b, A + 0x14c, 2 << 8);
    write(&mut b, A + 8, REG | 9);
    for (t, target) in [(179, A), (194, A + 256), (209, A)] {
        write(&mut b, TIM8_BASE + 20, 1);
        b.sync(Tick(t));
        for unit in [A, A + 256] {
            assert_eq!(b.read32(&(), unit).unwrap() & 64 != 0, unit == target);
            write(&mut b, unit, 96);
        }
    }
}

// RM0351 TIM3_OR1 TI1_RMP, COMP1 to input capture.
#[test]
fn comp_capture() {
    let mut b = Stm32l476Bus::new(false);
    let tim = 0x40000400;
    for (a, v) in [
        (RCC_BASE + 0x60, 1),
        (RCC_BASE + 0x58, 2),
        (tim + 0x50, 1),
        (tim + 24, 1),
        (tim + 32, 1),
        (COMP_BASE, 1 | 1 << 4 | 3 << 22),
    ] {
        write(&mut b, a, v);
    }
    b.set_analog_input(14, Some(2000));
    assert_eq!(b.read32(&(), tim + 16).unwrap() & 2, 2);
}

// RM0351 §18.4.31, one master DMA request per pair.
#[test]
fn packed_dma_waits_for_both_results() {
    let mut b = powered(A);
    b.set_analog_input(1, Some(660));
    b.set_analog_input(2, Some(1320));
    write(&mut b, A + 0x108, 0);
    write(&mut b, A + 0x108, REG);
    b.sync(Tick(160));
    write(&mut b, CCR, 1 << 16 | 7 | 2 << 14);
    write(&mut b, A + 12, 1);
    let c = DMA1_BASE + 8;
    for (addr, v) in [
        (RCC_BASE + 0x48, 1),
        (c + 4, 1),
        (c + 8, CCR + 4),
        (c + 12, SRAM_BASE),
        (c, 0xa01),
    ] {
        write(&mut b, addr, v);
    }
    for (unit, ch) in [(A, 1), (A + 256, 2)] {
        write(&mut b, unit + 48, ch << 6);
        write(&mut b, unit + 8, REG | 1);
    }
    b.sync(Tick(164));
    write(&mut b, A + 8, REG | 5);
    b.sync(Tick(182));
    assert_eq!(b.read32(&(), c + 4), Ok(1));
    b.sync(Tick(185));
    assert_eq!(b.read32(&(), c + 4), Ok(0));
    assert_eq!(b.read32(&(), SRAM_BASE), Ok(819 | 1638 << 16));
    assert_eq!(b.read32(&(), A).unwrap() & 4, 0);
    assert_eq!(b.read32(&(), ADC2_BASE).unwrap() & 4, 0);
}

// RM0351 Table 161 and §24.8.1. Selector five routes TIM6 to filters 0/1 and TIM7 to 2/3.
#[test]
fn dfsdm_timer_selects_injected_filter_pair() {
    use mimop::state::SaveState;
    let mut s = common::program(&[0xe7fe]);
    let d = DFSDM1_BASE;
    for (a, v) in [
        (RCC_BASE + 0x58, 48),
        (RCC_BASE + 0x60, 1 << 24),
        (d, 0x80002080),
        (TIM6_BASE + 4, 32),
        (TIM6_BASE + 44, 19),
        (TIM6_BASE + 20, 1),
        (TIM6_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for i in 0..4 {
        s.cpu_write32(d + 0x100 + 128 * i, 0x2501).unwrap();
    }
    s.run_until(Tick(10));
    let mut restored = common::program(&[0xe7fe]);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(19));
    assert_eq!(s.cpu_read32(d + 0x108).unwrap() & 8192, 0);
    s.run_until(Tick(20));
    while restored.current_tick() < Tick(20) {
        assert!(restored.step_one());
    }
    for s in [&mut s, &mut restored] {
        s.cpu_write32(d + 16, 17).unwrap();
        for i in 0..4 {
            assert_eq!(
                s.cpu_read32(d + 0x118 + 128 * i).unwrap(),
                if i < 2 { 17 << 8 } else { 0 }
            );
        }
    }
}

// RM0351 §19.4. An update generated by EGR has the same three-cycle latency as overflow.
#[test]
fn dac_tim6_software_update() {
    let mut b = Stm32l476Bus::new(false);
    let d = 0x40007400;
    let t = 0x40001000;
    for (a, v) in [
        (RCC_BASE + 0x58, 1 << 29 | 16),
        (t + 4, 32),
        (d, 5),
        (d + 8, 345),
        (t + 20, 1),
    ] {
        b.write32(&(), a, v).unwrap();
        assert_eq!(b.take_unsupported(), None);
    }
    b.sync(Tick(2));
    assert_eq!(b.read32(&(), d + 44), Ok(0));
    b.sync(Tick(3));
    assert_eq!(b.read32(&(), d + 44), Ok(345));
}

// RM0351 §19, Sample and hold mode requires a continuous LSI clock.
#[test]
fn dac_sample_hold_clock_loss() {
    let mut b = Stm32l476Bus::new(false);
    const D: u32 = 0x40007400;
    b.write32(&(), RCC_BASE + 0x58, 1 << 29).unwrap();
    b.write32(&(), RCC_BASE + 0x94, 0x601).unwrap();
    b.sync(Tick(8));
    assert_eq!(b.read32(&(), RCC_BASE + 0x94).unwrap() & 3, 3);
    b.write32(&(), D + 60, 4 << 16).unwrap();
    b.write32(&(), D, 1 << 16).unwrap();
    assert_eq!(b.take_unsupported(), None);
    b.write32(&(), RCC_BASE + 0x94, 0x600).unwrap();
    assert!(b.take_unsupported().unwrap().contains("LSI"));
}
