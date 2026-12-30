use mimop_core::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32f411::system::Stm32f411System as System;
const KR: u32 = 0x4000_3000;
const RESET_FLAGS: u32 = 0x4002_3874;
const IWDGRSTF: u32 = 1 << 29;
fn system() -> System {
    boot(System::new(None))
}
include!("../../tests/stm32_watchdog.rs");
