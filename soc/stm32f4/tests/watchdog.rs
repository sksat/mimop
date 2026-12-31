use mimop::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32f4::system::Stm32f411System as System;
const KR: u32 = 0x4000_3000;
const RESET_FLAGS: u32 = 0x4002_3874;
const IWDGRSTF: u32 = 1 << 29;
fn system() -> System {
    boot(System::new(None))
}
include!("../../tests/stm32_watchdog.rs");

const APB_ENR: u32 = 0x4002_3840;
const WWDGEN: u32 = 1 << 11;
const WWDG: u32 = 0x4000_2c00;
const WWDGRSTF: u32 = 1 << 30;
const RCC_GCR: Option<u32> = None;
const DBG_FREEZE: u32 = 0xe004_2008;
const DBG_WWDG: u32 = 1 << 11;

const TIM2_IRQ: u32 = 28;
const STANDBY: u32 = 2;
const STATUS: u32 = 4;
const SBF: u32 = 2;
include!("../../tests/stm32_deep_watchdog.rs");
