//! Sources of the system break: RM0351 §§2.4.1, 5.2.2, 6.2.10 and 9.2.8.
use mimop::{state::SaveState, time::Tick};
use mimop_stm32l476::{memory_map::*, system::Stm32l476System as System};

const CR: u32 = RCC_BASE;
const CFGR: u32 = RCC_BASE + 8;
const PLLCFGR: u32 = RCC_BASE + 12;
const CIFR: u32 = RCC_BASE + 0x1c;
const CICR: u32 = RCC_BASE + 0x20;
const PWR_CR2: u32 = PWR_BASE + 4;
const PWR_SR2: u32 = PWR_BASE + 0x14;
const CFGR2: u32 = SYSCFG_BASE + 0x1c;
const BDTR: [u32; 5] = [
    TIM1_BASE + 0x44,
    TIM8_BASE + 0x44,
    TIM15_BASE + 0x44,
    TIM16_BASE + 0x44,
    TIM17_BASE + 0x44,
];
const BKE: u32 = 1 << 12;
const MOE: u32 = 1 << 15;

/// Flash holds `b .` at reset and an NMI handler that returns at once.
fn system() -> System {
    let mut s = System::with_oscillators(true, Some(8_000_000));
    let flash = s.bus_mut();
    flash.load_flash(0, &0x2000_5000u32.to_le_bytes());
    for n in 1..98 {
        flash.load_flash(4 * n, &0x0800_0401u32.to_le_bytes());
    }
    flash.load_flash(4, &0x0800_0201u32.to_le_bytes());
    flash.load_flash(0x200, &[0xfe, 0xe7]);
    // adds r4, #1; bx lr
    flash.load_flash(0x400, &[0x01, 0x34, 0x70, 0x47]);
    s.reset().unwrap();
    enable(&mut s);
    s
}
fn enable(s: &mut System) {
    write(
        s,
        &[
            (RCC_BASE + 0x58, 1 << 28),
            (RCC_BASE + 0x60, 1 << 11 | 1 << 13 | 7 << 16 | 1),
        ],
    );
}
fn write(s: &mut System, writes: &[(u32, u32)]) {
    for &(a, v) in writes {
        s.cpu_write32(a, v).unwrap();
    }
}
fn run(s: &mut System, ticks: u64) {
    s.run_until(Tick(s.current_tick().0 + ticks));
    assert!(s.halt_reason().is_none(), "{:?}", s.halt_reason());
}
/// Whether the break holds MOE of all timers with a break input low.
fn broken(s: &mut System) -> bool {
    let low = BDTR.map(|a| {
        s.cpu_write32(a, BKE | MOE).unwrap();
        s.cpu_read32(a).unwrap() & MOE == 0
    });
    assert!(low.iter().all(|x| *x == low[0]), "{low:?}");
    low[0]
}

#[test]
fn hse_failure_switches_sysclk_and_repeats_the_nmi() {
    for (source, stopwuck) in [(2, 0), (2, 1), (3, 0), (3, 1)] {
        let mut s = system();
        write(&mut s, &[(CR, 1 << 16 | 1 << 19 | 0x63)]);
        if source == 3 {
            write(
                &mut s,
                &[
                    (PLLCFGR, 3 | 16 << 8 | 1 << 24 | 1 << 25),
                    (CR, 1 << 16 | 1 << 24 | 0x63),
                ],
            );
            run(&mut s, 100);
        }
        write(&mut s, &[(CFGR, source | stopwuck << 15)]);
        assert_eq!(s.cpu_read32(CFGR).unwrap() >> 2 & 3, source);
        assert_ne!(s.cpu_read32(CR).unwrap() & 1 << 19, 0);
        assert!(!broken(&mut s));

        assert!(s.inject_hse_failure());
        assert_eq!(s.cpu_read32(CFGR).unwrap() & 15, stopwuck * 5);
        assert_eq!(s.cpu_read32(CR).unwrap() & 0x0303_0000, 0);
        assert_eq!(s.cpu_read32(CIFR).unwrap() & 1 << 8, 1 << 8);
        assert!(broken(&mut s));
        assert!(!s.inject_hse_failure());

        run(&mut s, 500);
        assert!(s.cpu().read_reg(4) > 3);
        write(&mut s, &[(CICR, 1 << 8)]);
        run(&mut s, 100);
        let count = s.cpu().read_reg(4);
        run(&mut s, 100);
        assert_eq!(s.cpu().read_reg(4), count);
        assert!(!broken(&mut s));
    }
}

#[test]
fn unwatched_hse_failure_is_not_detected() {
    let mut s = system();
    write(&mut s, &[(CR, 1 << 16 | 0x63)]);
    assert!(!s.inject_hse_failure());
    write(&mut s, &[(CR, 1 << 19 | 0x63)]);
    assert!(!s.inject_hse_failure());
}

#[test]
fn supply_voltage_drives_pvd_break_and_exti() {
    let mut s = system();
    write(
        &mut s,
        &[
            (PWR_CR2, 1 | 3 << 1),
            (EXTI_BASE + 8, 1 << 16),
            (EXTI_BASE, 1 << 16),
        ],
    );
    let output = |s: &mut System| s.cpu_read32(PWR_SR2).unwrap() >> 11 & 1;
    for (mv, low) in [(2550, 0), (2499, 1), (2599, 1), (2600, 0)] {
        s.set_vdd_mv(mv);
        assert_eq!(output(&mut s), low, "{mv}");
        assert!(!broken(&mut s));
    }
    assert_eq!(s.cpu_read32(EXTI_BASE + 20), Ok(1 << 16));
    run(&mut s, 1);
    assert_eq!(s.cpu_read32(0xe000_e200).unwrap() & 2, 2);

    write(&mut s, &[(CFGR2, 4)]);
    s.set_vdd_mv(2000);
    assert!(broken(&mut s));
    let mut copy = System::new(true);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    for s in [&mut s, &mut copy] {
        assert!(broken(s));
        s.set_vdd_mv(3300);
        assert!(!broken(s));
    }
    s.set_vdd_mv(2000);
    s.reset().unwrap();
    enable(&mut s);
    write(&mut s, &[(PWR_CR2, 1 | 3 << 1)]);
    assert_eq!(output(&mut s), 1);
    // PLS 7 compares PVD_IN on PB7 with VREFINT.
    write(&mut s, &[(PWR_CR2, 1 | 7 << 1)]);
    for (mv, low) in [(1300, 0), (1211, 1), (1212, 0)] {
        s.bus_mut().set_analog_input(204, Some(mv));
        assert_eq!(output(&mut s), low, "{mv}");
    }
}

#[test]
fn sram2_parity_error_needs_the_option_and_the_lock() {
    let mut s = system();
    assert!(!s.inject_sram_parity_error());
    let f = FLASH_INTERFACE_BASE;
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
        &[(f + 0x20, options & !(1 << 24)), (f + 20, 1 << 17)],
    );
    s.run_until(Tick(3_000_000));
    s.cpu_write32(f + 20, 1 << 27).unwrap();
    run(&mut s, 10);
    enable(&mut s);

    assert!(s.inject_sram_parity_error());
    assert_eq!(s.cpu_read32(CFGR2), Ok(1 << 8));
    assert!(!broken(&mut s));
    let before = s.cpu().read_reg(4);
    run(&mut s, 200);
    assert_eq!(s.cpu().read_reg(4), before + 1);
    write(&mut s, &[(CFGR2, 2)]);
    assert!(broken(&mut s));
    write(&mut s, &[(CFGR2, 1 << 8)]);
    assert_eq!(s.cpu_read32(CFGR2), Ok(2));
    assert!(!broken(&mut s));
}

/// RM0351 §30.3.16 and TIMx_BDTR.BKE. SBIF shows a break that BKE holds back.
#[test]
fn bke_gates_the_system_break() {
    let mut s = system();
    write(&mut s, &[(CR, 1 | 1 << 16 | 1 << 19)]);
    for a in BDTR {
        s.cpu_write32(a, MOE).unwrap();
    }
    assert!(s.inject_hse_failure());
    for (i, a) in BDTR.into_iter().enumerate() {
        let sr = a - 0x44 + 0x10;
        let flag = if i < 2 { 1 << 13 } else { 0 };
        assert_eq!(s.cpu_read32(a), Ok(MOE));
        assert_eq!(s.cpu_read32(sr).unwrap() & 0x2180, flag);
        s.cpu_write32(a, BKE | MOE).unwrap();
        assert_eq!(s.cpu_read32(a), Ok(BKE));
        let flag = if i < 2 { 1 << 13 } else { 1 << 7 };
        assert_eq!(s.cpu_read32(sr).unwrap() & 0x2180, flag);
    }
}
