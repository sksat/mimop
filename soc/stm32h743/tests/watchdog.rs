use mimop_core::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32h743::system::Stm32h743System as System;
const KR: u32 = 0x5800_4800;
const RESET_FLAGS: u32 = 0x5802_44d0;
const IWDGRSTF: u32 = 1 << 26;
fn system() -> System {
    boot(System::new(None))
}
include!("../../tests/stm32_watchdog.rs");
