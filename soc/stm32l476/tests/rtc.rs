mod common;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32l476::{memory_map::*, system::Stm32l476System};

#[test]
fn wake_from_stop_on_the_last_lse_cycle() {
    for mode in 0..=4 {
        let mut s = common::program(&[0xbf30, 0x2001, 0xe7fe]);
        s.cpu_mut().primask = true;
        for (a, v) in [
            (0xe000ed10, 4),
            (RCC_BASE + 0x58, 1 << 28 | 1 << 10),
            (PWR_BASE, 0x300 | mode),
            (RCC_BASE + 0x90, 0x8101),
            (RTC_BASE + 36, 202),
            (RTC_BASE + 36, 83),
            (RTC_BASE + 20, 1),
            (RTC_BASE + 8, 0x4403),
            (RTC_BASE + 0xcc, 42),
            (EXTI_BASE, 1 << 20),
            (EXTI_BASE + 8, 1 << 20),
            (0xe000e100, 8),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        assert_eq!(s.cpu_read32(RTC_BASE + 0xcc), Ok(42));
        let due = 64 + (4 * s.sys_clk_hz() as u64).div_ceil(32768);
        s.run_until(Tick(due - 1));
        assert!(s.is_sleeping());
        assert_eq!(s.cpu_read32(EXTI_BASE + 20), Ok(0));
        let mut b = Stm32l476System::new(true);
        b.restore_state(&s.save_state().unwrap()).unwrap();
        s.run_until(Tick(due + 2));
        for _ in 0..3 {
            assert!(b.step_one());
        }
        for m in [&mut s, &mut b] {
            if mode >= 3 {
                m.cpu_write32(RCC_BASE + 0x58, 1 << 28 | 1024).unwrap();
                assert_eq!(m.cpu_read32(RTC_BASE + 0xcc), Ok(42));
                assert_eq!(
                    m.cpu_read32(PWR_BASE + 16).unwrap() & 256,
                    if mode == 3 { 256 } else { 0 }
                );
                continue;
            }
            assert_eq!(m.cpu().r[0], 1);
            assert_eq!(m.cpu_read32(EXTI_BASE + 20), Ok(1 << 20));
            assert_eq!(m.cpu_read32(0xe000e200).unwrap() & 8, 8);
        }
    }
}

#[test]
fn pa0_tamper_erases_backup() {
    use mimop_stm32l476::gpio::PortId;
    let mut s = common::program(&[0xe7fe]);
    s.bus_mut().set_external(PortId::A, 0, Some(false));
    for (a, v) in [
        (RCC_BASE + 0x58, 1 << 28 | 1024),
        (PWR_BASE, 0x300),
        (RCC_BASE + 0x90, 0x8101),
        (RTC_BASE + 0x50, 42),
        (RTC_BASE + 0x40, 8),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(100));
    assert_eq!(s.cpu_read32(RTC_BASE + 0x50), Ok(42));
    s.bus_mut().set_external(PortId::A, 0, Some(true));
    assert_eq!(s.cpu_read32(RTC_BASE + 0x50), Ok(0));
    assert_ne!(s.cpu_read32(RTC_BASE + 12).unwrap() & 0x4000, 0);
}

#[test]
fn watchdog_does_not_turn_standby_into_rtc_stop() {
    let mut s = common::program(&[0xbf30, 0xe7fe]);
    for (a, v) in [
        (0xe000ed10, 4),
        (RCC_BASE + 0x58, 1 << 28 | 1 << 10),
        (PWR_BASE, 0x303),
        (RCC_BASE + 0x90, 0x8101),
        (IWDG_BASE, 0xcccc),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(10));
    assert!(s.is_sleeping());
}
