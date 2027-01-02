//! On-chip signals at the timer inputs (RM0383 §§13.4.21, 14.5.11, RM0390 §§17.4.20, 18.5.11).
use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::{bus::Stm32f4Bus, chip::F4Chip, f411::Stm32f411, f446::Stm32f446};

const RCC: u32 = 0x4002_3800;
const PWR: u32 = 0x4000_7000;
const RTC: u32 = 0x4000_2800;
const TIM5: u32 = 0x4000_0c00;
const TIM11: u32 = 0x4001_4800;
const SPDIF: u32 = 0x4000_4000;
const SR: u32 = 0x10;
const CCMR1: u32 = 0x18;
const CCMR2: u32 = 0x1c;
const CCER: u32 = 0x20;
const ARR: u32 = 0x2c;
const CCR1: u32 = 0x34;
const CCR4: u32 = 0x40;
const OR: u32 = 0x50;

fn bus<C: F4Chip>() -> Stm32f4Bus<C> {
    let mut b = Stm32f4Bus::<C>::new(Some(8_000_000));
    all(
        &mut b,
        &[
            (RCC + 0x40, 1 << 3 | 1 << 28),
            (RCC + 0x44, 1 << 18),
            (PWR, 256),
            // HSI runs HCLK at 16 MHz. HSE, LSI and LSE run beside it.
            (RCC, 1 | 1 << 16),
            (RCC + 8, 8 << 16),
            (RCC + 0x74, 1),
            (RCC + 0x70, 1 | 2 << 8 | 1 << 15),
            (TIM5 + ARR, !0),
            (TIM11 + ARR, 0xffff),
        ],
    );
    b
}
fn all<C: F4Chip>(b: &mut Stm32f4Bus<C>, writes: &[(u32, u32)]) {
    for &(a, v) in writes {
        b.write32(&(), a, v).unwrap();
        assert_eq!(b.take_unsupported(), None, "{a:#x} = {v:#x}");
    }
}
fn read<C: F4Chip>(b: &mut Stm32f4Bus<C>, a: u32) -> u32 {
    b.read32(&(), a).unwrap()
}
fn captures<C: F4Chip>(
    b: &mut Stm32f4Bus<C>,
    (base, flag, ccr): (u32, u32, u32),
    end: u64,
) -> Vec<u32> {
    let mut out = Vec::new();
    while let Some(t) = b.next_event().filter(|t| t.0 <= end) {
        b.set_now(t);
        if read(b, base + SR) & flag != 0 {
            out.push(read(b, base + ccr));
        }
    }
    b.set_now(Tick(end));
    out
}

fn clocks_are_captured<C: F4Chip>() {
    for (base, option, period) in [
        (TIM5, 1 << 6, 500.0),
        (TIM5, 2 << 6, 16e6 / 32768.0),
        (TIM11, 2, 16.0),
    ] {
        let mut b = bus::<C>();
        let channel = if base == TIM5 {
            all(&mut b, &[(base + CCMR2, 0x100), (base + CCER, 0x1000)]);
            (base, 16, CCR4)
        } else {
            all(&mut b, &[(base + CCMR1, 1), (base + CCER, 1)]);
            (base, 2, CCR1)
        };
        all(&mut b, &[(base + OR, option), (base, 1)]);
        let c = captures(&mut b, channel, 60_000);
        assert!(c.len() > 100);
        let sum = f64::from(c[c.len() - 1] - c[0]);
        assert!(
            (sum - period * (c.len() - 1) as f64).abs() <= 1.0,
            "{base:#x}: {c:?}"
        );
    }
}
#[test]
fn internal_clocks_are_captured() {
    clocks_are_captured::<Stm32f411>();
    clocks_are_captured::<Stm32f446>();
}

fn wakeup_is_captured<C: F4Chip>() {
    let mut b = bus::<C>();
    all(
        &mut b,
        &[
            (RTC + 0x24, 0xca),
            (RTC + 0x24, 0x53),
            (RTC + 0x14, 0),
            (RTC + 8, 1 << 10 | 1 << 14),
            (TIM5 + OR, 3 << 6),
            (TIM5 + CCMR2, 0x100),
            (TIM5 + CCER, 0x1000),
            (TIM5, 1),
        ],
    );
    assert_eq!(captures(&mut b, (TIM5, 16, CCR4), 30_000).len(), 1);
}
#[test]
fn rtc_wakeup_reaches_tim5() {
    wakeup_is_captured::<Stm32f411>();
    wakeup_is_captured::<Stm32f446>();
}

// RM0390 §27.3. The signal toggles at every sub-frame.
#[test]
fn spdif_frames_are_captured_by_tim11() {
    let mut b = bus::<Stm32f446>();
    all(
        &mut b,
        &[
            (RCC + 0x40, 1 << 16 | 1 << 28),
            // PLL_R is 1 when the PLL is off, so PLLI2S_P supplies the kernel.
            (RCC + 4, 8 | 192 << 6 | 1 << 22 | 4 << 24 | 2 << 28),
            (RCC, 1 | 1 << 16 | 1 << 24),
            (SPDIF, 3),
            (TIM11 + OR, 1),
            (TIM11 + CCMR1, 1),
            (TIM11 + CCER, 1),
            (TIM11, 1),
        ],
    );
    let mut t = 0;
    let mut captured = Vec::new();
    for preamble in [0xe8u32, 0xe4, 0xe2, 0xe4] {
        for j in 0..64 {
            t += 10;
            b.set_now(Tick(t));
            let level = if j < 8 {
                preamble & 128 >> j != 0
            } else {
                j / 2 % 2 == 0
            };
            b.spdif_symbol(0, level, 10);
        }
        if read(&mut b, TIM11 + SR) & 2 != 0 {
            captured.push(read(&mut b, TIM11 + CCR1));
        }
    }
    assert_eq!(captured, [80, 80 + 2 * 640]);
}
