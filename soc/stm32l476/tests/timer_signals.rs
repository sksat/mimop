//! On-chip signals at the timer inputs (RM0351 TIMx_OR1 and TIMx_OR2).
mod common;
use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32l476::{bus::Stm32l476Bus as Bus, gpio::PortId, memory_map::*};

const SMCR: u32 = 8;
const SR: u32 = 0x10;
const CCMR1: u32 = 0x18;
const CCMR2: u32 = 0x1c;
const CCER: u32 = 0x20;
const CNT: u32 = 0x24;
const CCR1: u32 = 0x34;
const OR1: u32 = 0x50;
const OR2: u32 = 0x60;
const CMP1: u32 = 0x4001_0200;

fn bus() -> Bus {
    let mut b = Bus::with_oscillators(true, Some(8_000_000));
    // MSI at 4 MHz runs HCLK. Every other oscillator is ready after 1000 ticks.
    for (a, v) in [
        (RCC_BASE, 0x1_0161),
        (RCC_BASE + 0x4c, 7 | 1 << 13),
        (RCC_BASE + 0x58, 7 | 1 << 10 | 1 << 28),
        (RCC_BASE + 0x60, 1 | 1 << 11 | 1 << 13 | 7 << 16),
        (RCC_BASE + 0x94, 0x601),
        (PWR_BASE, 0x300),
        (RCC_BASE + 0x90, 1 | 3 << 8 | 1 << 15),
    ] {
        write(&mut b, a, v);
    }
    b.sync(Tick(1000));
    b
}
fn write(b: &mut Bus, a: u32, v: u32) {
    b.write32(&(), a, v).unwrap();
    assert_eq!(b.take_unsupported(), None, "{a:#x} = {v:#x}");
}
fn read(b: &mut Bus, a: u32) -> u32 {
    b.read32(&(), a).unwrap()
}
fn captures(b: &mut Bus, base: u32, end: u64) -> Vec<u32> {
    let mut out = Vec::new();
    while let Some(t) = b.next_event().filter(|t| t.0 <= end) {
        b.sync(t);
        if read(b, base + SR) & 2 != 0 {
            out.push(read(b, base + CCR1));
        }
    }
    b.sync(Tick(end));
    out
}

#[test]
fn internal_clocks_are_captured() {
    let mco = |select: u32, divide: u32| select << 24 | divide << 28;
    for (base, select, cfgr, period) in [
        (TIM15_BASE, 1, 0, 4e6 / 32768.0),
        (TIM16_BASE, 1, 0, 125.0),
        (TIM16_BASE, 2, 0, 4e6 / 32768.0),
        (TIM16_BASE, 5, 0, 16.0),
        (TIM16_BASE, 6, mco(1, 4), 16.0),
        (TIM17_BASE, 2, 0, 16.0),
        (TIM17_BASE, 3, mco(4, 4), 8.0),
        (TIM17_BASE, 3, mco(6, 1), 250.0),
        (TIM17_BASE, 3, mco(7, 0), 4e6 / 32768.0),
    ] {
        let mut b = bus();
        for (a, v) in [
            (RCC_BASE + 8, cfgr),
            (base + OR1, select),
            (base + CCMR1, 1),
            (base + CCER, 1),
            (base, 1),
        ] {
            write(&mut b, a, v);
        }
        let c = captures(&mut b, base, 30_000);
        let sum = u32::from(c[c.len() - 1].wrapping_sub(c[0]) as u16);
        assert!(c.len() > 50);
        assert!(
            (f64::from(sum) - period * (c.len() - 1) as f64).abs() <= 1.0,
            "{base:#x} {select} {cfgr:#x}: {c:?}"
        );
    }
}

// The input is sampled at the timer clock, which MSI itself drives here.
#[test]
fn msi_is_captured_by_a_faster_timer() {
    let mut b = bus();
    for (a, v) in [
        // HSI16 runs HCLK.
        (RCC_BASE + 8, 1),
        (TIM17_BASE + OR1, 1),
        (TIM17_BASE + CCMR1, 1),
        (TIM17_BASE + CCER, 1),
        (TIM17_BASE, 1),
    ] {
        write(&mut b, a, v);
    }
    let c = captures(&mut b, TIM17_BASE, 1400);
    assert!(c.len() > 90);
    assert!(c.windows(2).all(|w| w[1] - w[0] == 4));
}

#[test]
fn comparators_lse_and_watchdogs_reach_etr() {
    for (base, select, pin, lanes) in [
        (TIM1_BASE, 1, 14, 0),
        (TIM1_BASE, 2, 202, 0),
        (TIM8_BASE, 1, 14, 0),
        (TIM8_BASE, 2, 202, 0),
        (TIM2_BASE, 1, 14, 0),
        (TIM2_BASE, 2, 202, 0),
        (TIM3_BASE, 1, 14, 0),
        // ETRSEL takes the pad and the watchdogs away.
        (TIM1_BASE, 1, 14, 5),
    ] {
        let mut b = bus();
        for (a, v) in [
            (CMP1, 0xc0_0001),
            (CMP1 + 4, 0xc0_0001),
            (base + OR1, lanes),
            (base + OR2, select << 14 | 1),
            (base + SMCR, 1 << 14),
            (base, 1),
        ] {
            write(&mut b, a, v);
        }
        for i in 0..6 {
            b.sync(Tick(1010 + 10 * i));
            b.set_analog_input(pin, Some(if i % 2 == 0 { 2000 } else { 0 }));
        }
        assert_eq!(read(&mut b, base + CNT), 3, "{base:#x} {select}");
    }
    let mut b = bus();
    for (a, v) in [
        (TIM2_BASE + OR1, 2),
        (TIM2_BASE + SMCR, 1 << 14),
        (TIM2_BASE, 1),
    ] {
        write(&mut b, a, v);
    }
    b.sync(Tick(401_000));
    assert!((3276..=3277).contains(&read(&mut b, TIM2_BASE + CNT)));
}

// RM0351 §18.4.29 and TIM1_OR1, TIM8_OR1. The watchdog output follows each conversion.
#[test]
fn adc_watchdogs_clock_through_etr() {
    for (adc, base, field) in [
        (ADC1_BASE, TIM1_BASE, 0),
        (ADC3_BASE, TIM1_BASE, 2),
        (ADC2_BASE, TIM8_BASE, 0),
        (ADC3_BASE, TIM8_BASE, 2),
    ] {
        for watchdog in 1..=3 {
            let mut b = bus();
            for (a, v) in [
                (ADC_COMMON_BASE + 8, 1 << 16),
                (adc + 8, 0),
                (adc + 8, 1 << 28),
            ] {
                write(&mut b, a, v);
            }
            b.sync(Tick(1100));
            for (a, v) in [
                (adc + 48, 1 << 6),
                (adc + 12, 1 << 23),
                (adc + 0xa0, 2),
                (adc + 0xa4, 2),
                (adc + 0x1c + watchdog * 4, 0x0080_0000),
                (adc + 8, 1 << 28 | 1),
                (base + OR1, watchdog << field),
                (base + SMCR, 1 << 14),
                (base, 1),
            ] {
                write(&mut b, a, v);
            }
            b.sync(Tick(1110));
            // The flag stays set. Only the output makes new edges.
            for (i, mv) in [0, 3300, 3300, 0, 3300].into_iter().enumerate() {
                b.set_analog_input(1, Some(mv));
                write(&mut b, adc + 8, 1 << 28 | 5);
                b.sync(Tick(1200 + 50 * i as u64));
            }
            assert_eq!(read(&mut b, base + CNT), 2, "{adc:#x} AWD{watchdog}");
            // ADDIS releases the output.
            write(&mut b, adc + 8, 1 << 28 | 2);
            write(&mut b, adc + 8, 1 << 28 | 1);
            b.sync(Tick(1500));
            write(&mut b, adc + 8, 1 << 28 | 5);
            b.sync(Tick(1550));
            assert_eq!(read(&mut b, base + CNT), 3);
        }
    }
}

#[test]
fn comparators_reach_tim2_ti4_and_tim3_ti1() {
    for (base, or, off, ccmr, ccer, flag) in [
        (TIM2_BASE, 1 << 2, CCMR2, 0x100, 0x1000, 16),
        (TIM2_BASE, 3 << 2, CCMR2, 0x100, 0x1000, 16),
        (TIM3_BASE, 1, CCMR1, 1, 1, 2),
    ] {
        let mut b = bus();
        for (a, v) in [
            (CMP1, 1),
            (base + OR1, or),
            (base + off, ccmr),
            (base + CCER, ccer),
            (base, 1),
        ] {
            write(&mut b, a, v);
        }
        b.sync(Tick(1050));
        b.set_analog_input(14, Some(2000));
        assert_ne!(read(&mut b, base + SR) & flag, 0);
    }
}

// RM0351 TIM15_OR1.ENCODER_MODE.
#[test]
fn tim15_captures_the_encoder_pads_of_other_timers() {
    for (mode, port, pins, af) in [
        (1, PortId::A, [0, 1], 1),
        (2, PortId::A, [6, 7], 2),
        (3, PortId::B, [6, 7], 2),
    ] {
        let mut b = bus();
        let gpio = GPIOA_BASE + 0x400 * port.index() as u32;
        write(&mut b, gpio + 32, pins.map(|p| af << (4 * p)).iter().sum());
        let mode_r = pins.map(|p| 3 << (2 * p)).iter().sum::<u32>();
        let value = read(&mut b, gpio) & !mode_r | pins.map(|p| 2 << (2 * p)).iter().sum::<u32>();
        write(&mut b, gpio, value);
        for pin in pins {
            b.set_external(port, pin, Some(false));
        }
        for (a, v) in [
            (TIM15_BASE + OR1, mode << 1),
            (TIM15_BASE + CCMR1, 0x101),
            (TIM15_BASE + CCER, 0x11),
            (TIM15_BASE, 1),
        ] {
            write(&mut b, a, v);
        }
        b.sync(Tick(1040));
        b.set_external(port, pins[0], Some(true));
        b.sync(Tick(1070));
        b.set_external(port, pins[1], Some(true));
        assert_eq!(read(&mut b, TIM15_BASE + SR) & 6, 6, "{mode}");
        let (first, second) = (
            read(&mut b, TIM15_BASE + CCR1),
            read(&mut b, TIM15_BASE + CCR1 + 4),
        );
        assert_eq!((first, second), (40, 70));
    }
}

#[test]
fn rtc_wakeup_reaches_tim16() {
    let mut b = bus();
    for (a, v) in [
        (RTC_BASE + 0x24, 0xca),
        (RTC_BASE + 0x24, 0x53),
        (RTC_BASE + 0x14, 0),
        (RTC_BASE + 8, 1 << 10 | 1 << 14),
        (TIM16_BASE + OR1, 3),
        (TIM16_BASE + CCMR1, 1),
        (TIM16_BASE + CCER, 1),
        (TIM16_BASE, 1),
    ] {
        write(&mut b, a, v);
    }
    assert_eq!(captures(&mut b, TIM16_BASE, 9000).len(), 1);
}

// RM0351 §34.3. LPTIM2 has no encoder mode.
#[test]
fn lptim_encoder_bits_depend_on_the_instance() {
    let mut s = common::program(&[0xbf00]);
    s.cpu_write32(0x4002_1058, 1 << 31).unwrap();
    s.cpu_write32(0x4002_105c, 1 << 5).unwrap();
    for (base, encoder) in [(0x4000_7c00, true), (0x4000_9400, false)] {
        s.cpu_write32(base + 12, 1 << 24).unwrap();
        assert_eq!(s.cpu_read32(base + 12).unwrap() != 0, encoder);
    }
}
