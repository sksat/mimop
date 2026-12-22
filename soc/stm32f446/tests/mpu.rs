use essiun_stm32f446::system::Stm32f446System as System;

fn new() -> System {
    System::new(None)
}

#[path = "../../stm32-mainline/tests/support/m4_mpu.rs"]
mod contract;
use essiun_stm32f446::memory_map::FLASH_SIZE;
const UNMODELLED: u32 = 0x4000_2800;
