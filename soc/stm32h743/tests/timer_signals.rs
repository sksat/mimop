//! On-chip signals at the timer and LPTIM inputs
//! (RM0433 TIMx_AF1.ETRSEL, TIMx_TISEL, tables 358–362 and §43.7.10).
mod common;
use common::*;
use mimop::time::Tick;
use mimop_stm32h743::{adc::Pad, gpio::PortId};

const TIM1: u32 = 0x4001_0000;
const TIM8: u32 = 0x4001_0400;
const TIM15: u32 = 0x4001_4000;
const TIM16: u32 = 0x4001_4400;
const TIM17: u32 = 0x4001_4800;
const TIM2: u32 = 0x4000_0000;
const TIM3: u32 = 0x4000_0400;
const TIM4: u32 = 0x4000_0800;
const TIM5: u32 = 0x4000_0c00;
const TIM12: u32 = 0x4000_1800;
const SMCR: u32 = 8;
const SR: u32 = 0x10;
const CCMR1: u32 = 0x18;
const CCMR2: u32 = 0x1c;
const CCER: u32 = 0x20;
const CNT: u32 = 0x24;
const CCR1: u32 = 0x34;
const AF1: u32 = 0x60;
const TISEL: u32 = 0x68;
const HCLK: f64 = 64e6;

fn timers() -> Bus {
    let mut b = bus().with_lse(32_768);
    for (a, v) in [
        (R + 0xe8, 0x4f),
        (R + 0xf0, 3 | 7 << 16),
        (R + 0xf4, 1 << 14 | 1 << 16),
        (R + 0xe0, 0x7ff),
    ] {
        w(&mut b, a, v);
    }
    b
}
fn all(b: &mut Bus, writes: &[(u32, u32)]) {
    for &(a, v) in writes {
        w(b, a, v);
        assert_eq!(b.take_unsupported(), None, "{a:#x} = {v:#x}");
    }
}
fn captures(b: &mut Bus, base: u32, end: u64) -> Vec<u32> {
    let mut out = Vec::new();
    while let Some(t) = b.next_event().filter(|t| t.0 <= end) {
        b.sync(t);
        if r(b, base + SR) & 2 != 0 {
            out.push(r(b, base + CCR1));
        }
    }
    b.sync(Tick(end));
    out
}

#[test]
fn internal_clocks_are_captured() {
    let mco1 = |select: u32, divide: u32| select << 22 | divide << 18;
    let mco2 = |select: u32, divide: u32| select << 29 | divide << 25;
    for (base, select, cfgr, hz) in [
        (TIM15, 4, 0, 32768.0),
        (TIM15, 5, 0, 4e6),
        (TIM15, 6, mco2(0, 15), HCLK / 15.0),
        (TIM15, 6, mco2(2, 2), 4e6),
        (TIM15, 6, mco2(5, 1), 32e3),
        (TIM16, 1, 0, 32e3),
        (TIM16, 2, 0, 32768.0),
        (TIM17, 2, 8 << 8, 1e6),
        (TIM17, 3, mco1(0, 8), 8e6),
        (TIM17, 3, mco1(1, 1), 32768.0),
        (TIM17, 3, mco1(4, 12), 4e6),
    ] {
        let mut b = timers();
        all(
            &mut b,
            &[
                (P, 256),
                (R + 0x70, 1),
                (R + 0x74, 1),
                // HSI, CSI, HSI48 and a bypassed HSE.
                (R, 0x5_1081),
                (R + 16, cfgr),
                (base + TISEL, select),
                (base + CCMR1, 1),
                (base + CCER, 1),
                (base, 1),
            ],
        );
        let c = captures(&mut b, base, 60_000);
        assert!(c.len() > 20, "{base:#x} {select} {cfgr:#x}");
        let sum: u32 = c
            .windows(2)
            .map(|w| u32::from(w[1].wrapping_sub(w[0]) as u16))
            .sum();
        assert!(
            (f64::from(sum) - HCLK / hz * (c.len() - 1) as f64).abs() <= 1.0,
            "{base:#x} {select} {cfgr:#x}: {c:?}"
        );
    }
}

#[test]
fn comparators_reach_etr_and_ti() {
    const COMP1: u32 = 0x5800_380c;
    for (base, select) in [
        (TIM1, 1),
        (TIM1, 2),
        (TIM8, 1),
        (TIM8, 2),
        (TIM2, 1),
        (TIM2, 2),
        (TIM3, 1),
    ] {
        let mut b = timers();
        all(
            &mut b,
            &[
                (COMP1, 7 | 1 << 16),
                (COMP1 + 4, 1 | 16 | 2 << 16),
                (base + AF1, select << 14 | 1),
                (base + SMCR, 1 << 14),
                (base, 1),
            ],
        );
        for i in 0..6 {
            b.sync(Tick(10 + 10 * i));
            b.set_adc_pad(Pad::Pb0, Some(if i % 2 == 0 { 2000 } else { 0 }))
                .unwrap();
        }
        assert_eq!(r(&mut b, base + CNT), 3, "{base:#x} {select}");
    }
    for (base, tisel, ccmr, ccer, flag) in [
        (TIM1, 1, CCMR1, 1, 2),
        (TIM8, 1, CCMR1, 1, 2),
        (TIM2, 2 << 24, CCMR2, 0x1000, 16),
        (TIM3, 3, CCMR1, 1, 2),
    ] {
        let mut b = timers();
        all(
            &mut b,
            &[
                (COMP1, 7 | 1 << 16),
                (COMP1 + 4, 1 | 16 | 2 << 16),
                (base + TISEL, tisel),
                (base + ccmr, if ccmr == CCMR1 { 1 } else { 0x100 }),
                (base + CCER, ccer),
                (base, 1),
            ],
        );
        b.sync(Tick(50));
        b.set_adc_pad(Pad::Pb0, Some(2000)).unwrap();
        assert_eq!(r(&mut b, base + SR) & flag, flag, "{base:#x}");
    }
}

// RM0433 §25.4.30. The watchdog output follows each conversion.
#[test]
fn adc_watchdogs_clock_through_etr() {
    const ON: u32 = 1 << 28 | 3 << 8;
    for (adc, pad, base, first) in [
        (0x4002_2000, Pad::Pa0C, TIM1, 3),
        (0x5802_6000, Pad::Pc2C, TIM1, 6),
        (0x4002_2100, Pad::Pa0C, TIM8, 3),
        (0x5802_6000, Pad::Pc2C, TIM8, 6),
    ] {
        for watchdog in 0..3u32 {
            let mut b = timers();
            let channel = if adc == 0x4002_2100 { 4 } else { 0 };
            let pad = if adc == 0x4002_2100 { Pad::Pc4 } else { pad };
            all(
                &mut b,
                &[
                    (R + 0xd8, 33),
                    (R + 0xe0, 0x7ff | 1 << 24 | 1 << 21),
                    ((adc & !1023) + 0x308, 1 << 16),
                    (adc + 8, ON),
                ],
            );
            b.sync(Tick(640));
            let low = [0x20, 0xb0, 0xb8][watchdog as usize];
            all(
                &mut b,
                &[
                    (adc + 12, 1 << 31 | 1 << 23 | 1 << 12),
                    (adc + 28, 1 << channel),
                    (adc + 48, channel << 6),
                    (adc + 0xa0, 1 << channel),
                    (adc + 0xa4, 1 << channel),
                    (adc + low, 0),
                    (adc + low + 4, 0x8000),
                    (adc + 8, ON | 1),
                    (base + AF1, (first + watchdog) << 14),
                    (base + SMCR, 1 << 14),
                    (base, 1),
                ],
            );
            b.sync(Tick(700));
            // The flag stays set. Only the output makes new edges.
            for (i, mv) in [0, 3300, 3300, 0, 3300].into_iter().enumerate() {
                b.set_adc_pad(pad, Some(mv)).unwrap();
                w(&mut b, adc + 8, ON | 5);
                b.sync(Tick(1000 + 300 * i as u64));
            }
            assert_eq!(b.take_unsupported(), None);
            assert_eq!(r(&mut b, base + CNT), 2, "{adc:#x} AWD{watchdog}");
        }
    }
}

#[test]
fn lse_clocks_tim2_through_etr() {
    let mut b = timers();
    all(
        &mut b,
        &[
            (P, 256),
            (R + 0x70, 1),
            (TIM2 + AF1, 3 << 14),
            (TIM2 + SMCR, 1 << 14),
            (TIM2, 1),
        ],
    );
    b.sync(Tick(6_400_000));
    assert!((3276..=3277).contains(&r(&mut b, TIM2 + CNT)));
}

/// Starts block B of SAI `i` with frames of 1024 ticks, or block A if `block` is zero.
fn sai(b: &mut Bus, i: usize, block: u32) {
    let (base, en, bit, mux, shift) = [
        (0x4001_5800, 0xf0, 22, 80, 0),
        (0x4001_5c00, 0xf0, 23, 80, 6),
        (0x4001_6000, 0xf0, 24, 80, 6),
        (0x5800_5400, 0xf4, 21, 88, if block == 0 { 21 } else { 24 }),
    ][i];
    let enabled = r(b, R + en);
    w(b, R + en, enabled | 1 << bit);
    w(b, R + mux, 4 << shift);
    let base = base + 32 * block;
    // 16-bit frame with a one-bit active-high FS. 64 kernel cycles for each bit.
    all(
        b,
        &[
            (base + 12, 15 | 1 << 17),
            (base + 16, 65536),
            (base + 4, 1 << 16 | 4 << 20 | 1 << 7),
        ],
    );
}

#[test]
fn sai_frames_clock_tim2_and_tim5() {
    for (base, select, i, block) in [
        (TIM2, 4, 0, 0),
        (TIM2, 5, 0, 1),
        (TIM5, 1, 1, 0),
        (TIM5, 2, 1, 1),
    ] {
        let mut b = timers();
        all(
            &mut b,
            &[
                (base + AF1, select << 14),
                (base + SMCR, 1 << 14),
                (base, 1),
            ],
        );
        sai(&mut b, i, block);
        // One sync must deliver every frame in order.
        b.sync(Tick(1024 * 10));
        assert_eq!(r(&mut b, base + CNT), 10, "{base:#x} {select}");
    }
}

// RM0433 §52.3 and TIM12_TISEL. The signal toggles at every sub-frame.
#[test]
fn spdif_frames_are_captured_by_tim12() {
    let mut b = timers();
    let enabled = r(&mut b, R + 0xe8);
    all(
        &mut b,
        &[
            (R + 0xe8, enabled | 1 << 16),
            (R + 0x50, 3 << 20),
            (TIM12 + TISEL, 1),
            (TIM12 + CCMR1, 1),
            (TIM12 + CCER, 1),
            (TIM12, 1),
            (0x4000_4000, 3),
        ],
    );
    let mut t = 0;
    let mut captured = Vec::new();
    for preamble in [0xe8u32, 0xe4, 0xe2, 0xe4] {
        for j in 0..64 {
            t += 10;
            b.sync(Tick(t));
            let level = if j < 8 {
                preamble & 128 >> j != 0
            } else {
                j / 2 % 2 == 0
            };
            b.spdif_symbol(0, level, 10);
        }
        if r(&mut b, TIM12 + SR) & 2 != 0 {
            captured.push(r(&mut b, TIM12 + CCR1));
        }
    }
    assert_eq!(captured, [80, 80 + 2 * 640]);
}

#[test]
fn rtc_wakeup_reaches_tim16() {
    let mut b = timers();
    const T: u32 = 0x5800_4000;
    all(
        &mut b,
        &[
            (P, 256),
            (R + 0x74, 1),
            (R + 0x70, 0x8200),
            (T + 36, 202),
            (T + 36, 83),
            (T + 20, 0),
            (T + 8, 1 << 10 | 1 << 14),
            (TIM16 + TISEL, 3),
            (TIM16 + CCMR1, 1),
            (TIM16 + CCER, 1),
            (TIM16, 1),
        ],
    );
    assert_eq!(captures(&mut b, TIM16, 100_000).len(), 1);
}

#[test]
fn tim15_captures_the_pads_of_other_timers() {
    for (select, port, pins, af) in [
        (1, PortId::A, [0, 1], 1u32),
        (2, PortId::A, [6, 7], 2),
        (3, PortId::B, [6, 7], 2),
    ] {
        let mut b = timers();
        let gpio = 0x5802_0000 + 0x400 * port as u32;
        let mode = r(&mut b, gpio);
        let keep = pins.map(|p| !(3 << (2 * p))).iter().fold(!0, |m, v| m & v);
        all(
            &mut b,
            &[
                (gpio + 32, pins.map(|p| af << (4 * p)).iter().sum()),
                (
                    gpio,
                    mode & keep | pins.map(|p| 2 << (2 * p)).iter().sum::<u32>(),
                ),
            ],
        );
        for pin in pins {
            b.gpio_mut(port).set_external(pin, Some(false));
        }
        all(
            &mut b,
            &[
                (TIM15 + TISEL, select * 0x101),
                (TIM15 + CCMR1, 0x101),
                (TIM15 + CCER, 0x11),
                (TIM15, 1),
            ],
        );
        for (t, pin) in [(40, pins[0]), (70, pins[1])] {
            b.sync(Tick(t));
            b.gpio_mut(port).set_external(pin, Some(true));
            b.sync(Tick(t));
        }
        assert_eq!(r(&mut b, TIM15 + SR) & 6, 6, "{select}");
        assert_eq!(r(&mut b, TIM15 + CCR1), 40);
        assert_eq!(r(&mut b, TIM15 + CCR1 + 4), 70);
    }
}

#[test]
fn a_reserved_input_halts() {
    for (base, off, v) in [(TIM1, TISEL, 2), (TIM4, TISEL, 1), (TIM5, TISEL, 3)] {
        let mut b = timers();
        w(&mut b, base + off, v);
        halt(&mut b, "input selection");
    }
    for (base, select) in [(TIM1, 9), (TIM2, 6), (TIM3, 2), (TIM4, 1), (TIM5, 3)] {
        let mut b = timers();
        w(&mut b, base + AF1, select << 14);
        halt(&mut b, "ETRSEL");
    }
}

const LPTIM: [(u32, u32, u32); 5] = [
    (0x4000_2400, 0xe8, 9),
    (0x5800_2400, 0xf4, 9),
    (0x5800_2800, 0xf4, 10),
    (0x5800_2c00, 0xf4, 11),
    (0x5800_3000, 0xf4, 12),
];

#[test]
fn sai_frames_trigger_and_clock_the_lptims() {
    for (lptim, trigger, i, block) in [
        (2, 4, 0, 0),
        (2, 5, 0, 1),
        (3, 4, 1, 0),
        (3, 5, 1, 1),
        (4, 3, 3, 0),
        (4, 4, 3, 1),
    ] {
        let mut b = timers();
        let (base, en, bit) = LPTIM[lptim];
        let enabled = r(&mut b, R + en);
        all(
            &mut b,
            &[
                (R + en, enabled | 1 << bit),
                (base + 12, 1 << 17 | trigger << 13),
                (base + 16, 1),
                (base + 24, 0xffff),
                (base + 16, 5),
            ],
        );
        b.sync(Tick(100));
        sai(&mut b, i, block);
        b.sync(Tick(163));
        assert_eq!(r(&mut b, base) & 4, 0);
        b.sync(Tick(266));
        assert_eq!(r(&mut b, base) & 4, 4, "LPTIM{} {trigger}", lptim + 1);
        assert_eq!(r(&mut b, base + 28), 100);
    }
    for block in 0..2 {
        let mut b = timers();
        let (base, en, bit) = LPTIM[2];
        let enabled = r(&mut b, R + en);
        all(
            &mut b,
            &[
                (R + en, enabled | 1 << bit),
                (base + 36, 1 + block),
                (base + 12, 1 << 23),
                (base + 16, 1),
                (base + 24, 0xffff),
                (base + 16, 5),
            ],
        );
        sai(&mut b, 3, block);
        b.sync(Tick(1024 * 10 + 20));
        assert_eq!(r(&mut b, base + 28), 10);
    }
}

// RM0433 §43.3. Only LPTIM1 and LPTIM2 have the encoder mode.
#[test]
fn lptim_encoder_bits_depend_on_the_instance() {
    for (i, (base, en, bit)) in LPTIM.into_iter().enumerate() {
        let mut b = timers();
        let enabled = r(&mut b, R + en);
        all(
            &mut b,
            &[(R + en, enabled | 1 << bit), (base + 12, 1 << 24)],
        );
        assert_eq!(r(&mut b, base + 12) != 0, i < 2);
    }
}
