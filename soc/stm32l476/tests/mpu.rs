use essiun_stm32l476::system::Stm32l476System as System;

fn new() -> System {
    System::new(true)
}

#[path = "../../stm32-mainline/tests/support/m4_mpu.rs"]
mod contract;
