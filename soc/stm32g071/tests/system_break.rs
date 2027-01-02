//! Sources of the system break: RM0444 §§2.3, 4.2.2, 5.2.9 and 8.1.2.

use mimop::{state::SaveState, time::Tick};
use mimop_stm32g071::system::Stm32g071System as System;

const RCC: u32 = 0x4002_1000;
const CR: u32 = RCC;
const CFGR: u32 = RCC + 8;
const PLLCFGR: u32 = RCC + 12;
const CIFR: u32 = RCC + 0x1c;
const CICR: u32 = RCC + 0x20;
const PWR_CR2: u32 = 0x4000_7004;
const PWR_SR2: u32 = 0x4000_7014;
const CFGR2: u32 = 0x4001_0018;
const EXTI: u32 = 0x4002_1800;
const BDTR: [u32; 4] = [0x4001_2c44, 0x4001_4044, 0x4001_4444, 0x4001_4844];
const BKE: u32 = 1 << 12;
const MOE: u32 = 1 << 15;

/// Flash holds `b .` at reset and an NMI handler that returns at once.
fn system(hse: bool) -> System {
    let mut s = System::new(hse.then_some(8_000_000));
    let flash = s.bus_mut();
    flash.load_flash(0, &0x2000_5000u32.to_le_bytes());
    for n in 1..48 {
        flash.load_flash(4 * n, &0x0800_0201u32.to_le_bytes());
    }
    flash.load_flash(4, &0x0800_0101u32.to_le_bytes());
    flash.load_flash(0x100, &[0xfe, 0xe7]);
    // adds r4, #1; bx lr
    flash.load_flash(0x200, &[0x01, 0x34, 0x70, 0x47]);
    s.reset().unwrap();
    write(
        &mut s,
        &[
            (RCC + 0x3c, 1 << 28),
            (RCC + 0x40, 1 << 11 | 7 << 16 | 1),
            (RCC + 0x34, 0x2f),
        ],
    );
    s
}
fn write(s: &mut System, writes: &[(u32, u32)]) {
    for &(a, v) in writes {
        s.cpu_write32(a, v).unwrap();
    }
}
/// Whether the break holds MOE of TIM1, TIM15, TIM16 and TIM17 low.
fn broken(s: &mut System) -> bool {
    let low = BDTR.map(|a| {
        s.cpu_write32(a, BKE | MOE).unwrap();
        s.cpu_read32(a).unwrap() & MOE == 0
    });
    assert!(low.iter().all(|x| *x == low[0]), "{low:?}");
    low[0]
}

#[test]
fn hse_failure_switches_to_hsi_and_repeats_the_nmi() {
    for pll in [false, true] {
        let mut s = system(true);
        write(&mut s, &[(CR, 1 << 16 | 1 << 8 | 1 << 19)]);
        if pll {
            write(
                &mut s,
                &[
                    (PLLCFGR, 3 | 16 << 8 | 1 << 28 | 1 << 29),
                    (CR, 1 << 16 | 1 << 8 | 1 << 24),
                ],
            );
        }
        let source = if pll { 2 } else { 1 };
        write(&mut s, &[(CFGR, source)]);
        assert_eq!(s.cpu_read32(CFGR).unwrap() >> 3 & 7, source);
        // CSSON stays set when firmware writes 0.
        assert_ne!(s.cpu_read32(CR).unwrap() & 1 << 19, 0);
        assert!(!broken(&mut s));

        assert!(s.inject_hse_failure());
        assert_eq!(s.cpu_read32(CFGR).unwrap() & 63, 0);
        assert_eq!(s.cpu_read32(CR).unwrap() & 0x0303_0500, 0x500);
        assert_eq!(s.cpu_read32(CIFR), Ok(1 << 8));
        assert_eq!(s.bus().hclk_hz(), 16_000_000);
        assert!(broken(&mut s));
        // The failed oscillator is off, so a second failure is not seen.
        assert!(!s.inject_hse_failure());

        s.run_until(Tick(s.current_tick().0 + 500));
        assert!(s.cpu().r[4] > 3, "{}", s.cpu().r[4]);
        write(&mut s, &[(CICR, 1 << 8)]);
        s.run_until(Tick(s.current_tick().0 + 100));
        let count = s.cpu().r[4];
        s.run_until(Tick(s.current_tick().0 + 100));
        assert_eq!(s.cpu().r[4], count);
        assert_eq!(s.cpu_read32(CIFR), Ok(0));
        assert!(!broken(&mut s));
        assert!(s.halt_reason().is_none());
    }
}

#[test]
fn unwatched_hse_failure_is_not_detected() {
    let mut s = system(true);
    write(&mut s, &[(CR, 1 << 16 | 1 << 8)]);
    assert!(!s.inject_hse_failure());
    write(&mut s, &[(CR, 1 << 19 | 1 << 8)]);
    assert!(!s.inject_hse_failure());
    assert_eq!(s.cpu_read32(CIFR), Ok(0));
}

#[test]
fn supply_voltage_drives_pvd_break_and_exti() {
    let mut s = system(false);
    // PVDRT 2.5 V and PVDFT 2.4 V. EXTI line 16 watches the rising output.
    write(
        &mut s,
        &[
            (PWR_CR2, 1 | 2 << 1 | 2 << 4),
            (EXTI, 1 << 16),
            (EXTI + 0x80, 1 << 16),
        ],
    );
    let output = |s: &mut System| s.cpu_read32(PWR_SR2).unwrap() >> 11 & 1;
    for (mv, low) in [(2450, 0), (2399, 1), (2499, 1), (2500, 0)] {
        s.set_vdd_mv(mv);
        assert_eq!(output(&mut s), low, "{mv}");
        assert!(!broken(&mut s));
    }
    assert_eq!(s.cpu_read32(EXTI + 12), Ok(1 << 16));
    s.run_until(Tick(1));
    assert_eq!(s.cpu_read32(0xe000_e200).unwrap() & 2, 2);

    write(&mut s, &[(CFGR2, 4)]);
    s.set_vdd_mv(2300);
    assert!(broken(&mut s));
    // PVD_LOCK also protects PWR_CR2.
    write(&mut s, &[(PWR_CR2, 0)]);
    assert_eq!(output(&mut s), 1);
    let mut copy = System::new(None);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    for s in [&mut s, &mut copy] {
        assert!(broken(s));
        s.set_vdd_mv(3300);
        assert!(!broken(s));
    }
    // The supply is outside the reset domain.
    s.set_vdd_mv(2300);
    s.reset().unwrap();
    write(
        &mut s,
        &[(RCC + 0x3c, 1 << 28), (PWR_CR2, 1 | 2 << 1 | 2 << 4)],
    );
    assert_eq!(output(&mut s), 1);
}

#[test]
fn pvd_in_is_compared_with_vrefint() {
    let mut s = system(false);
    write(&mut s, &[(PWR_CR2, 1 | 7 << 4)]);
    for (mv, low) in [(1300, 0), (1211, 1), (1212, 0)] {
        s.bus_mut().set_analog_input(204, Some(mv));
        assert_eq!(s.cpu_read32(PWR_SR2).unwrap() >> 11 & 1, low, "{mv}");
    }
}

#[test]
fn sram_parity_error_needs_the_option_and_the_lock() {
    let mut s = system(false);
    assert!(!s.inject_sram_parity_error());
    let f = 0x4002_2000;
    write(
        &mut s,
        &[
            (f + 8, 0x4567_0123),
            (f + 8, 0xcdef_89ab),
            (f + 12, 0x0819_2a3b),
            (f + 12, 0x4c5d_6e7f),
        ],
    );
    let options = s.cpu_read32(f + 0x20).unwrap();
    write(
        &mut s,
        &[(f + 0x20, options & !(1 << 22)), (f + 20, 1 << 17)],
    );
    s.run_until(Tick(400_000));
    s.cpu_write32(f + 20, 1 << 27).unwrap();
    s.run_until(Tick(400_010));
    write(&mut s, &[(RCC + 0x40, 1 << 11 | 7 << 16 | 1)]);

    assert!(s.inject_sram_parity_error());
    assert_eq!(s.cpu_read32(CFGR2), Ok(1 << 8));
    assert!(!broken(&mut s));
    let before = s.cpu().r[4];
    s.run_until(Tick(s.current_tick().0 + 200));
    // The NMI and the HardFault each run the handler once.
    assert_eq!(s.cpu().r[4], before + 2);
    write(&mut s, &[(CFGR2, 2)]);
    assert!(broken(&mut s));
    write(&mut s, &[(CFGR2, 1 << 8)]);
    assert_eq!(s.cpu_read32(CFGR2), Ok(2));
    assert!(!broken(&mut s));
}

// A reset of the timer does not release a level that is still active.
#[test]
fn break_level_survives_a_timer_reset() {
    let mut s = system(false);
    write(&mut s, &[(PWR_CR2, 1), (CFGR2, 4)]);
    s.set_vdd_mv(1900);
    write(&mut s, &[(RCC + 0x30, 1 << 11), (RCC + 0x30, 0)]);
    assert!(broken(&mut s));
}
