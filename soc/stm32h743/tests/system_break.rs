//! Sources of the system break: RM0433 §§6.5.3, 8.5.3 and 12.3.6.
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::system::Stm32h743System as System;

const RCC: u32 = 0x5802_4400;
const CFGR: u32 = RCC + 0x10;
const CIFR: u32 = RCC + 0x64;
const CICR: u32 = RCC + 0x68;
const PWR_CR1: u32 = 0x5802_4800;
const PWR_CSR1: u32 = 0x5802_4804;
const SYSCFG_CFGR: u32 = 0x5800_0418;
const EXTI: u32 = 0x5800_0000;
const BDTR: [u32; 5] = [
    0x4001_0044,
    0x4001_0444,
    0x4001_4044,
    0x4001_4444,
    0x4001_4844,
];
const BKE: u32 = 1 << 12;
const MOE: u32 = 1 << 15;

/// Flash holds `b .` at reset and an NMI handler that returns at once.
fn system() -> System {
    let mut s = System::new(Some(8_000_000));
    let flash = s.bus_mut();
    flash.load_flash(0, &0x2000_5000u32.to_le_bytes());
    for n in 1..166 {
        flash.load_flash(4 * n, &0x0800_0401u32.to_le_bytes());
    }
    flash.load_flash(4, &0x0800_0301u32.to_le_bytes());
    flash.load_flash(0x300, &[0xfe, 0xe7]);
    // adds r4, #1; bx lr
    flash.load_flash(0x400, &[0x01, 0x34, 0x70, 0x47]);
    s.reset().unwrap();
    enable(&mut s);
    s
}
fn enable(s: &mut System) {
    write(s, &[(RCC + 0xf0, 3 | 7 << 16), (RCC + 0xf4, 2)]);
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
fn hse_failure_switches_to_hsi_and_repeats_the_nmi() {
    for pll in [false, true] {
        let mut s = system();
        write(&mut s, &[(RCC, 1 | 1 << 16 | 1 << 19)]);
        if pll {
            write(
                &mut s,
                &[
                    (RCC + 0x28, 2 | 1 << 4 | 1 << 12),
                    (RCC + 0x2c, 3 << 2 | 7 << 16),
                    (RCC + 0x30, 31 | 1 << 9 | 1 << 16 | 1 << 24),
                    (RCC, 1 | 1 << 16 | 1 << 24),
                ],
            );
        }
        let source = if pll { 3 } else { 2 };
        write(&mut s, &[(CFGR, source)]);
        assert_eq!(s.cpu_read32(CFGR).unwrap() >> 3 & 7, source);
        assert_ne!(s.cpu_read32(RCC).unwrap() & 1 << 19, 0);
        assert!(!broken(&mut s));

        assert!(s.inject_hse_failure());
        assert_eq!(s.cpu_read32(CFGR).unwrap() & 63, 0);
        assert_eq!(s.cpu_read32(RCC).unwrap() & 0x3f03_0005, 5);
        assert_eq!(s.cpu_read32(CIFR), Ok(1 << 10));
        assert!(broken(&mut s));
        assert!(!s.inject_hse_failure());

        run(&mut s, 500);
        assert!(s.cpu().read_reg(4) > 3);
        write(&mut s, &[(CICR, 1 << 10)]);
        run(&mut s, 100);
        let count = s.cpu().read_reg(4);
        run(&mut s, 100);
        assert_eq!(s.cpu().read_reg(4), count);
        assert!(!broken(&mut s));
    }
}

#[test]
fn hse_failure_keeps_an_independent_sysclk() {
    let mut s = system();
    write(&mut s, &[(RCC, 1 << 7), (CFGR, 1)]);
    write(&mut s, &[(RCC, 1 << 7 | 1 << 16)]);
    assert!(!s.inject_hse_failure());
    write(&mut s, &[(RCC, 1 << 7 | 1 << 16 | 1 << 19)]);
    assert!(s.inject_hse_failure());
    assert_eq!(s.cpu_read32(CFGR).unwrap() & 63, 9);
}

#[test]
fn supply_voltage_drives_pvd_break_and_exti() {
    let mut s = system();
    write(
        &mut s,
        &[
            (PWR_CR1, 1 << 4 | 3 << 5),
            (EXTI, 1 << 16),
            (EXTI + 0x80, 1 << 16),
        ],
    );
    let output = |s: &mut System| s.cpu_read32(PWR_CSR1).unwrap() >> 4 & 1;
    for (mv, low) in [(2450, 0), (2399, 1), (2499, 1), (2500, 0)] {
        s.set_vdd_mv(mv);
        assert_eq!(output(&mut s), low, "{mv}");
        assert!(!broken(&mut s));
    }
    assert_eq!(s.cpu_read32(EXTI + 0x88), Ok(1 << 16));
    run(&mut s, 1);
    assert_eq!(s.cpu_read32(0xe000_e200).unwrap() & 2, 2);

    write(&mut s, &[(SYSCFG_CFGR, 4)]);
    s.set_vdd_mv(2000);
    assert!(broken(&mut s));
    write(&mut s, &[(PWR_CR1, 0)]);
    assert_eq!(output(&mut s), 1);
    let mut copy = System::new(Some(8_000_000));
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    for s in [&mut s, &mut copy] {
        assert!(broken(s));
        s.set_vdd_mv(3300);
        assert!(!broken(s));
    }
    s.set_vdd_mv(2000);
    s.reset().unwrap();
    enable(&mut s);
    assert!(!broken(&mut s));
    write(&mut s, &[(PWR_CR1, 1 << 4 | 3 << 5)]);
    assert_eq!(output(&mut s), 1);
    // PLS 7 compares PVD_IN with VREFINT.
    write(&mut s, &[(PWR_CR1, 1 << 4 | 7 << 5)]);
    for (mv, low) in [(1300, 0), (1215, 1), (1216, 0)] {
        s.set_pvd_in_mv(mv);
        assert_eq!(output(&mut s), low, "{mv}");
    }
}
