use essiun_stm32l476::system::Stm32l476System as System;

fn new() -> System {
    System::new(true)
}

#[path = "../../stm32-mainline/tests/support/m4_mpu.rs"]
mod contract;
use essiun_stm32l476::memory_map::FLASH_SIZE;
const UNMODELLED: u32 = 0x4000_4c00;
