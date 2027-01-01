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
    for (a, ch) in [
        (A, 0),
        (A, 17),
        (ADC2_BASE, 18),
        (ADC3_BASE, 5),
        (ADC3_BASE, 0),
    ] {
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
