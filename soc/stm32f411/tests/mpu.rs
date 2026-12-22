use essiun_stm32f411::system::Stm32f411System as System;

fn new() -> System {
    System::new(None)
}

#[path = "../../stm32-mainline/tests/support/m4_mpu.rs"]
mod contract;
use essiun_stm32f411::memory_map::FLASH_SIZE;
const UNMODELLED: u32 = 0x4000_3400;
