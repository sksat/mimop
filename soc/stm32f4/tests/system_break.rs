//! The clock security system as a break source: RM0383 §§6.2.7 and 12.3.12, RM0390 §§6.2.7 and 16.3.12.
use mimop::{state::SaveState, time::Tick};
use mimop_stm32f4::{
    chip::F4Chip, f411::Stm32f411, f446::Stm32f446, system::Stm32f4System as System,
};

const CR: u32 = 0x4002_3800;
const CFGR: u32 = CR + 8;
const CIR: u32 = CR + 12;
const TIM1: u32 = 0x4001_0000;
const SR: u32 = 0x10;
const BDTR: u32 = 0x44;
const BKE: u32 = 1 << 12;
const MOE: u32 = 1 << 15;
const CSSON: u32 = 1 << 19;
const TIM8: u32 = 0x4001_0400;

/// Flash holds `b .` at reset and an NMI handler that returns at once.
fn system<C: F4Chip>() -> System<C> {
    let mut s = System::<C>::new(Some(8_000_000));
    let flash = s.bus_mut();
    flash.load_flash(0, &0x2000_5000u32.to_le_bytes());
    for n in 1..113 {
        flash.load_flash(4 * n, &0x0800_0401u32.to_le_bytes());
    }
    flash.load_flash(4, &0x0800_0201u32.to_le_bytes());
    flash.load_flash(0x200, &[0xfe, 0xe7]);
    // adds r4, #1; bx lr
    flash.load_flash(0x400, &[0x01, 0x34, 0x70, 0x47]);
    s.reset().unwrap();
    write(&mut s, &[(CR + 0x44, 3)]);
    s
}
fn write<C: F4Chip>(s: &mut System<C>, writes: &[(u32, u32)]) {
    for &(a, v) in writes {
        s.cpu_write32(a, v).unwrap();
    }
}
fn run<C: F4Chip>(s: &mut System<C>, ticks: u64) {
    s.run_until(Tick(s.current_tick().0 + ticks));
    assert!(s.halt_reason().is_none(), "{:?}", s.halt_reason());
}

fn hse_failure<C: F4Chip>(timers: &[u32]) {
    for pll in [false, true] {
        let mut s = system::<C>();
        if pll {
            // 8 MHz / 8 * 192 / 4 = 48 MHz.
            write(
                &mut s,
                &[
                    (CR + 4, 8 | 192 << 6 | 1 << 16 | 1 << 22 | 4 << 24 | 2 << 28),
                    (CR, 1 | 1 << 16 | CSSON | 5 << 24),
                    (0x4002_3c00, 1),
                ],
            );
        } else {
            write(&mut s, &[(CR, 1 | 1 << 16 | CSSON)]);
        }
        let source = if pll { 2 } else { 1 };
        write(&mut s, &[(CFGR, source)]);
        assert_eq!(s.cpu_read32(CFGR), Ok(source * 5));
        for t in timers {
            write(&mut s, &[(t + BDTR, MOE)]);
        }

        assert!(s.inject_hse_failure());
        assert_eq!(s.cpu_read32(CFGR), Ok(0));
        // HSION, HSIRDY and CSSON. HSE, PLL and PLLI2S are off.
        assert_eq!(s.cpu_read32(CR).unwrap() & 0x0f0b_0003, CSSON | 3);
        assert_eq!(s.cpu_read32(CIR), Ok(1 << 7));
        assert!(!s.inject_hse_failure());
        for t in timers {
            // BKE also enables the clock failure event.
            assert_eq!(s.cpu_read32(t + BDTR), Ok(MOE));
            assert_eq!(s.cpu_read32(t + SR), Ok(0));
            write(&mut s, &[(t + BDTR, BKE | MOE)]);
            assert_eq!(s.cpu_read32(t + BDTR), Ok(BKE));
            write(&mut s, &[(t + SR, 0)]);
            assert_eq!(s.cpu_read32(t + SR), Ok(1 << 7));
        }

        run(&mut s, 500);
        assert!(s.cpu().read_reg(4) > 3);
        let mut copy = System::<C>::new(Some(8_000_000));
        copy.restore_state(&s.save_state().unwrap()).unwrap();
        for s in [&mut s, &mut copy] {
            write(s, &[(CIR, 1 << 23)]);
            run(s, 100);
            let count = s.cpu().read_reg(4);
            run(s, 100);
            assert_eq!(s.cpu().read_reg(4), count);
            for t in timers {
                write(s, &[(t + SR, 0), (t + BDTR, BKE | MOE)]);
                assert_eq!(s.cpu_read32(t + BDTR), Ok(BKE | MOE));
                assert_eq!(s.cpu_read32(t + SR), Ok(0));
            }
        }
    }
}
#[test]
fn hse_failure_breaks_the_advanced_timers() {
    hse_failure::<Stm32f411>(&[TIM1]);
    hse_failure::<Stm32f446>(&[TIM1, TIM8]);
}

#[test]
fn hse_failure_keeps_an_independent_sysclk() {
    let mut s = system::<Stm32f446>();
    write(&mut s, &[(CR, 1 | 1 << 16)]);
    assert!(!s.inject_hse_failure());
    write(&mut s, &[(CR, 1 | 1 << 16 | 1 << 24 | CSSON)]);
    let pll = s.cpu_read32(CR).unwrap() & 3 << 24;
    assert!(s.inject_hse_failure());
    assert_eq!(s.cpu_read32(CR).unwrap() & 3 << 24, pll);
}
