use mimop::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32g071::system::Stm32g071System as System;
const KR: u32 = 0x4000_3000;
const RESET_FLAGS: u32 = 0x4002_1060;
const IWDGRSTF: u32 = 1 << 29;
fn system() -> System {
    boot(System::new(None))
}
include!("../../tests/stm32_watchdog.rs");

const APB_ENR: u32 = 0x4002_103c;
const WWDGEN: u32 = 1 << 11;
const WWDG: u32 = 0x4000_2c00;
const WWDGRSTF: u32 = 1 << 30;
const RCC_GCR: Option<u32> = None;
const DBG_FREEZE: u32 = 0x4001_5808;
const DBG_WWDG: u32 = 1 << 11;

const TIM2_IRQ: u32 = 15;
const STANDBY: u32 = 0x203;
const STATUS: u32 = 16;
const SBF: u32 = 256;
include!("../../tests/stm32_deep_watchdog.rs");

// RM0444 §3.7.8 FLASH_OPTR.IWDG_STOP and IWDG_STDBY are independent.
#[test]
fn watchdog_options_survive_reset_and_sleep_snapshot() {
    for mode in [0, 1, 3] {
        let mut s = system();
        s.bus_mut().set_watchdog_options(mode == 3, mode != 3);
        s.reset().unwrap();
        s.bus_mut().load_flash(64, &0xbf30u16.to_le_bytes());
        for (addr, value) in [
            (APB_ENR, 1 << 28),
            (0x4000_7000, mode),
            (0xe000_ed10, 4),
            (KR, 0xcccc),
            (KR, 0x5555),
            (KR + 8, 3),
            (KR, 0xaaaa),
        ] {
            s.cpu_write32(addr, value).unwrap();
        }
        s.run_until(Tick(137));
        assert!(s.is_sleeping());
        let mut replay = s.fork().unwrap();
        replay.run_until(Tick(40000));
        assert!(replay.is_sleeping());
        assert_eq!(replay.last_watchdog_reset(), None);
    }
}
