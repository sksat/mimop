//! On-chip signals at the timer inputs (RM0444 TISEL, AF1, OR1 and RCC_CCIPR).
use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32g071::{bus::Stm32g071Bus as Bus, gpio::PortId};

const RCC: u32 = 0x4002_1000;
const TIM1: u32 = 0x4001_2c00;
const TIM2: u32 = 0x4000_0000;
const TIM14: u32 = 0x4000_2000;
const TIM15: u32 = 0x4001_4000;
const TIM16: u32 = 0x4001_4400;
const TIM17: u32 = 0x4001_4800;
const CMP1: u32 = 0x4001_0200;
const PWR: u32 = 0x4000_7000;
const RTC: u32 = 0x4000_2800;
const SMCR: u32 = 8;
const SR: u32 = 0x10;
const CCMR1: u32 = 0x18;
const CCER: u32 = 0x20;
const CNT: u32 = 0x24;
const ARR: u32 = 0x2c;
const CCR1: u32 = 0x34;
const BDTR: u32 = 0x44;
const OR1: u32 = 0x50;
const AF1: u32 = 0x60;
const TISEL: u32 = 0x68;

fn bus() -> Bus {
    let mut b = Bus::new(Some(8_000_000));
    // HSI16, HSE, LSE and LSI are ready. HCLK is 16 MHz.
    for (a, v) in [
        (RCC, 0x1_0500),
        (RCC + 0x34, 7),
        (RCC + 0x3c, 1 | 1 << 1 | 1 << 10 | 1 << 28),
        (RCC + 0x40, 1 | 1 << 11 | 1 << 15 | 7 << 16),
        (PWR, 1 << 8),
        (RCC + 0x5c, 1 | 1 << 8 | 1 << 15),
        (RCC + 0x60, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b
}
fn write(b: &mut Bus, writes: &[(u32, u32)]) {
    for &(a, v) in writes {
        b.write32(&(), a, v).unwrap();
        assert_eq!(b.halt_reason(), None, "{a:#x} = {v:#x}");
    }
}
fn read(b: &mut Bus, a: u32) -> u32 {
    b.read32(&(), a).unwrap()
}
/// Captures of `base` on TI1, read at each event up to `end`.
fn captures(b: &mut Bus, base: u32, end: u64) -> Vec<u32> {
    let mut out = Vec::new();
    while let Some(t) = b.next_event().filter(|t| t.0 <= end) {
        b.set_tick(t);
        if read(b, base + SR) & 2 != 0 {
            out.push(read(b, base + CCR1));
        }
    }
    b.set_tick(Tick(end));
    out
}
fn periods(c: &[u32]) -> Vec<u32> {
    c.windows(2)
        .map(|w| w[1].wrapping_sub(w[0]) & 65535)
        .collect()
}

// RM0444 §5.2.16. 16 MHz over each measured clock.
#[test]
fn internal_clocks_are_captured() {
    let mco = |select: u32, divide: u32| select << 24 | divide << 28;
    for (base, select, cfgr, period) in [
        (TIM16, 1, 0, 500.0),
        (TIM16, 2, 0, 488.28125),
        (TIM14, 1, 0, 488.28125),
        (TIM14, 2, 0, 64.0),
        (TIM17, 2, 0, 64.0),
        (TIM14, 3, mco(1, 7), 128.0),
        (TIM17, 3, mco(3, 6), 64.0),
        (TIM17, 3, mco(4, 5), 64.0),
        (TIM17, 3, mco(6, 0), 500.0),
        (TIM17, 3, mco(7, 1), 976.5625),
    ] {
        let mut b = bus();
        write(
            &mut b,
            &[
                (RCC + 8, cfgr),
                (base + TISEL, select),
                (base + CCMR1, 1),
                (base + CCER, 1),
                (base, 1),
            ],
        );
        let c = periods(&captures(&mut b, base, 60_000));
        assert!(c.len() > 50, "{base:#x} {select} {cfgr:#x}: {}", c.len());
        let sum: u32 = c.iter().sum();
        assert!(
            (f64::from(sum) - period * c.len() as f64).abs() <= 1.0,
            "{base:#x} {select}: {c:?}"
        );
        assert!(c.iter().all(|&p| (f64::from(p) - period).abs() < 1.0));
    }
}

#[test]
fn a_stopped_clock_gives_no_capture_or_event() {
    let mut b = bus();
    write(
        &mut b,
        &[
            (RCC + 0x60, 0),
            (TIM16 + TISEL, 1),
            (TIM16 + CCMR1, 1),
            (TIM16 + CCER, 1),
            (TIM16, 1),
        ],
    );
    assert!(captures(&mut b, TIM16, 2000).is_empty());
    write(&mut b, &[(RCC + 0x60, 1)]);
    assert_eq!(b.next_event(), Some(Tick(2250)));
    write(&mut b, &[(TIM16 + CCER, 0)]);
    assert_ne!(b.next_event(), Some(Tick(2250)));
}

// RM0444 §25.6.18. Only an enabled wake-up interrupt reaches TIM16.
#[test]
fn rtc_wakeup_reaches_tim16() {
    for enabled in [false, true] {
        let mut b = bus();
        write(
            &mut b,
            &[
                (RTC + 0x24, 0xca),
                (RTC + 0x24, 0x53),
                (RTC + 0x14, 0),
                (RTC + 0x18, 1 << 10 | u32::from(enabled) << 14),
                (TIM16 + TISEL, 3),
                (TIM16 + CCMR1, 1),
                (TIM16 + CCER, 1),
                (TIM16, 1),
            ],
        );
        let c = captures(&mut b, TIM16, 20_000);
        assert_eq!(c.len(), usize::from(enabled));
        write(&mut b, &[(RTC + 0x5c, 4)]);
        let c = captures(&mut b, TIM16, 40_000);
        assert_eq!(c.len(), usize::from(enabled));
    }
}

fn comparators(b: &mut Bus) {
    // PA1 and PA3 against a quarter of VREFINT.
    write(b, &[(CMP1, 1 | 2 << 8), (CMP1 + 4, 1 | 2 << 8)]);
}

// RM0444 §§21.4.27, 22.4.25. External clock mode 2 counts comparator edges.
#[test]
fn comparators_and_lse_clock_through_etr() {
    for (base, select, pin) in [(TIM1, 1, 1), (TIM1, 2, 3), (TIM2, 1, 1), (TIM2, 2, 3)] {
        let mut b = bus();
        comparators(&mut b);
        write(
            &mut b,
            &[
                (base + AF1, select << 14),
                (base + SMCR, 1 << 14),
                (base, 1),
            ],
        );
        for i in 0..6 {
            b.set_tick(Tick(10 + 10 * i));
            b.set_analog_input(pin, Some(if i % 2 == 0 { 2000 } else { 0 }));
        }
        assert_eq!(read(&mut b, base + CNT), 3, "{base:#x} {select}");
    }
    let mut b = bus();
    write(
        &mut b,
        &[(TIM2 + AF1, 3 << 14), (TIM2 + SMCR, 1 << 14), (TIM2, 1)],
    );
    b.set_tick(Tick(1_600_000));
    assert!((3276..=3277).contains(&read(&mut b, TIM2 + CNT)));
}

// RM0444 §21.3.6 figure of OCREF clearing: the output stays low until the next update.
#[test]
fn comparators_clear_ocref() {
    for (base, select, pin) in [(TIM1, 0, 1), (TIM1, 1, 3), (TIM2, 0, 1)] {
        let mut b = bus();
        comparators(&mut b);
        let (port, pad) = (0x5000_0000, if base == TIM1 { 8 } else { 5 });
        write(
            &mut b,
            &[
                (
                    port + if pad == 8 { 0x24 } else { 0x20 },
                    2 << (pad % 8 * 4),
                ),
                (port, 2 << (pad * 2)),
                (base + ARR, 99),
                (base + CCR1, 100),
                (base + CCMR1, 0xe0),
                (base + OR1, select),
                (base + CCER, 1),
                (base, 1),
            ],
        );
        if base == TIM1 {
            write(&mut b, &[(base + BDTR, 0x8000)]);
        }
        let high = |b: &mut Bus| read(b, port + 0x10) & (1 << pad) != 0;
        assert!(high(&mut b));
        b.set_tick(Tick(20));
        b.set_analog_input(pin, Some(2000));
        assert!(!high(&mut b), "{base:#x} {select}");
        b.set_tick(Tick(30));
        b.set_analog_input(pin, Some(0));
        b.set_tick(Tick(99));
        assert!(!high(&mut b));
        b.set_tick(Tick(100));
        assert!(high(&mut b));
    }
}

// RM0444 §25.5.20. TIM15 and TIM2 see the same pads.
#[test]
fn tim15_captures_the_encoder_pads_of_tim2() {
    let mut b = bus();
    write(
        &mut b,
        &[
            (0x5000_0020, 0x22),
            (0x5000_0000, 0xa),
            (TIM15 + TISEL, 0x101),
            (TIM15 + CCMR1, 0x101),
            (TIM15 + CCER, 0x11),
            (TIM15, 1),
        ],
    );
    for pin in [0, 1] {
        b.set_external(PortId::A, pin, Some(false));
    }
    b.set_tick(Tick(40));
    b.set_external(PortId::A, 0, Some(true));
    b.set_tick(Tick(70));
    b.set_external(PortId::A, 1, Some(true));
    assert_eq!(read(&mut b, TIM15 + SR) & 6, 6);
    assert_eq!(read(&mut b, TIM15 + CCR1), 40);
    assert_eq!(read(&mut b, TIM15 + CCR1 + 4), 70);
}

// RM0444 §5.2.13. PLLQCLK clocks TIM1 and TIM15 faster than HCLK.
#[test]
fn pllq_clocks_tim1_and_tim15() {
    for (base, select) in [(TIM1, 22), (TIM15, 24)] {
        let mut b = bus();
        write(
            &mut b,
            &[
                // VCO 128 MHz, R = 4, Q = 2.
                (RCC + 12, 2 | 8 << 8 | 1 << 24 | 1 << 25 | 1 << 28 | 3 << 29),
                (RCC, 0x101_0500),
                (RCC + 0x54, 1 << select),
                (base + ARR, 0xffff),
                (base + 0x34, 401),
                (base + 0x0c, 2),
                (base, 1),
            ],
        );
        assert_eq!(b.next_event(), Some(Tick(101)));
        b.set_tick(Tick(100));
        assert_eq!(read(&mut b, base + CNT), 400);
        // Without PLLQEN the counter stands still.
        write(
            &mut b,
            &[(RCC + 12, 2 | 8 << 8 | 1 << 25 | 1 << 28 | 3 << 29)],
        );
        b.set_tick(Tick(200));
        assert_eq!(read(&mut b, base + CNT), 400);
    }
}

#[test]
fn reserved_selections_halt() {
    for (a, v) in [
        (TIM1 + AF1, 6 << 14),
        (TIM16 + TISEL, 4),
        (TIM17 + TISEL, 1),
    ] {
        let mut b = bus();
        b.write32(&(), a, v).unwrap();
        assert!(b.halt_reason().unwrap().contains("unsupported: TIM"));
    }
}
