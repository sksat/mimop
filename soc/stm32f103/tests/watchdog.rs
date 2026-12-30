use mimop_core::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32f103::system::Stm32f103System as System;
const KR: u32 = 0x4000_3000;
const RESET_FLAGS: u32 = 0x4002_1024;
const IWDGRSTF: u32 = 1 << 29;
fn system() -> System {
    boot(System::new(None))
}
include!("../../tests/stm32_watchdog.rs");
