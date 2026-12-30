use mimop_core::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32h743::system::Stm32h743System as System;
const KR: u32 = 0x5800_4800;
const RESET_FLAGS: u32 = 0x5802_44d0;
const IWDGRSTF: u32 = 1 << 26;
fn system() -> System {
    boot(System::new(None))
}
include!("../../tests/stm32_watchdog.rs");

const APB_ENR: u32 = 0x5802_44e4;
const WWDGEN: u32 = 1 << 6;
const WWDG: u32 = 0x5000_3000;
const WWDGRSTF: u32 = 1 << 28;
const RCC_GCR: Option<u32> = Some(0x5802_44a0);
#[test]
fn ww1rsc_is_an_operating_condition() {
    use mimop_core::op_limits::OpLimitPolicy;
    for policy in [OpLimitPolicy::Strict, OpLimitPolicy::Warn] {
        let mut s = system();
        s.set_op_limit_policy(policy);
        s.bus_mut().write32(&(), APB_ENR, WWDGEN).unwrap();
        s.bus_mut().write32(&(), WWDG, WDGA | T6).unwrap();
        s.step_one();
        match policy {
            OpLimitPolicy::Strict => assert!(s.halt_reason().unwrap().contains("WW1RSC")),
            OpLimitPolicy::Warn => {
                assert_eq!(s.halt_reason(), None);
                assert!(s.op_limit_warnings()[0].contains("WW1RSC"));
                s.bus_mut().write32(&(), WWDG, WDGA).unwrap();
                s.step_one();
                assert_ne!(s.bus_mut().read32(&(), RESET_FLAGS).unwrap() & WWDGRSTF, 0);
            }
        }
    }
}
#[test]
fn h753_window_reset() {
    let mut s = boot(System::with_part(mimop_stm32h743::Part::H753, None));
    enable(&mut s);
    s.bus_mut().write32(&(), WWDG, WDGA).unwrap();
    s.step_one();
    assert_ne!(s.bus_mut().read32(&(), RESET_FLAGS).unwrap() & WWDGRSTF, 0);
}
const DBG_FREEZE: u32 = 0x5c00_1034;
const DBG_WWDG: u32 = 1 << 6;
