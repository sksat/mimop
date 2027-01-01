use mimop_stm32l476::system::Stm32l476System as System;

fn new() -> System {
    System::new(true)
}

#[path = "../../stm32-common/tests/support/m4_mpu.rs"]
mod contract;
use mimop_stm32l476::memory_map::FLASH_SIZE;
const UNMODELLED: u32 = mimop_stm32l476::memory_map::DAC_BASE;
