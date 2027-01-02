//! The clock security system as a break source: RM0008 §§7.2.7 and 14.3.12.
use mimop::{state::SaveState, time::Tick};
use mimop_stm32f103::system::Stm32f103System as System;

const CR: u32 = 0x4002_1000;
const CFGR: u32 = CR + 4;
const CIR: u32 = CR + 8;
const TIM1: u32 = 0x4001_2c00;
const SR: u32 = 0x10;
const BDTR: u32 = 0x44;
/// BKE, with BKP for the floating BKIN (PB12), which reads low.
const BKE: u32 = 1 << 12 | 1 << 13;
const MOE: u32 = 1 << 15;
const CSSON: u32 = 1 << 19;

/// Flash holds `b .` at reset and an NMI handler that returns at once.
fn system() -> System {
    let mut s = System::new(Some(8_000_000));
    let flash = s.bus_mut();
    flash.load_flash(0, &0x2000_5000u32.to_le_bytes());
    for n in 1..76 {
        flash.load_flash(4 * n, &0x0800_0401u32.to_le_bytes());
    }
    flash.load_flash(4, &0x0800_0201u32.to_le_bytes());
    flash.load_flash(0x200, &[0xfe, 0xe7]);
    // adds r4, #1; bx lr
    flash.load_flash(0x400, &[0x01, 0x34, 0x70, 0x47]);
    s.reset().unwrap();
    write(&mut s, &[(CR + 0x18, 1 << 11)]);
    s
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

#[test]
fn hse_failure_breaks_tim1_and_repeats_the_nmi() {
    for pll in [false, true] {
        let mut s = system();
        // The PLL takes HSE and multiplies it by 2.
        let source = if pll { 1 << 16 | 2 } else { 1 };
        write(
            &mut s,
            &[
                (CFGR, source & !3),
                (CR, 1 | 1 << 16 | CSSON | u32::from(pll) << 24),
                (CFGR, source),
                (TIM1 + BDTR, MOE),
            ],
        );
        assert_eq!(s.cpu_read32(CFGR), Ok(source | (source & 3) << 2));
        write(&mut s, &[(CR + 0x18, 1 << 11)]);

        assert!(s.inject_hse_failure());
        assert_eq!(s.cpu_read32(CFGR), Ok(source & !3));
        assert_eq!(s.cpu_read32(CR).unwrap() & 0x030b_0003, CSSON | 3);
        assert_eq!(s.cpu_read32(CIR), Ok(1 << 7));
        assert!(!s.inject_hse_failure());
        // BKE also enables the clock failure event.
        assert_eq!(s.cpu_read32(TIM1 + BDTR), Ok(MOE));
        assert_eq!(s.cpu_read32(TIM1 + SR), Ok(0));
        write(&mut s, &[(TIM1 + BDTR, BKE | MOE), (TIM1 + SR, 0)]);
        assert_eq!(s.cpu_read32(TIM1 + BDTR), Ok(BKE));
        assert_eq!(s.cpu_read32(TIM1 + SR), Ok(1 << 7));

        run(&mut s, 500);
        assert!(s.cpu().read_reg(4) > 3);
        let mut copy = System::new(Some(8_000_000));
        copy.restore_state(&s.save_state().unwrap()).unwrap();
        for s in [&mut s, &mut copy] {
            write(s, &[(CIR, 1 << 23)]);
            run(s, 100);
            let count = s.cpu().read_reg(4);
            run(s, 100);
            assert_eq!(s.cpu().read_reg(4), count);
            write(s, &[(TIM1 + SR, 0), (TIM1 + BDTR, BKE | MOE)]);
            assert_eq!(s.cpu_read32(TIM1 + BDTR), Ok(BKE | MOE));
            assert_eq!(s.cpu_read32(TIM1 + SR), Ok(0));
        }
    }
}

#[test]
fn hse_failure_needs_csson_and_keeps_an_independent_sysclk() {
    let mut s = system();
    write(&mut s, &[(CR, 1 | 1 << 16)]);
    assert!(!s.inject_hse_failure());
    write(&mut s, &[(CR, 1 | 1 << 16 | 1 << 24 | CSSON)]);
    assert!(s.inject_hse_failure());
    assert_eq!(s.cpu_read32(CR).unwrap() & 3 << 24, 3 << 24);
}
