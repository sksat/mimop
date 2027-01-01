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
fn active_use_only() {
    for (off, v) in [
        (12, 1 << 14),
        (12, 1 << 16),
        (12, 1 << 23),
        (16, 1),
        (0xb0, 2),
        (0xa0, 2),
        (0x308, 1 | 1 << 16),
    ] {
        let mut b = ready(A);
        write(&mut b, A + 48, 64);
        write(&mut b, A + off, v);
        b.write32(&(), A + 8, REG | 5).unwrap();
        assert!(b.take_unsupported().is_some(), "{off:x}");
    }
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
    assert_eq!(b.read16(&(), A + 64), Ok(0xfc00));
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
fn injected_edges_are_unsupported() {
    let mut b = ready(A);
    b.write32(&(), A + 0x4c, 1 << 6).unwrap();
    assert!(b.take_unsupported().unwrap().contains("JEXTEN"));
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
