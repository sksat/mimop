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
