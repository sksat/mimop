// Upstream: embassy/examples/stm32f4/src/bin/blinky.rs
// Commit: 84444a19eb57d978e3c09fcdc8e60cdd7278eb03 (embassy-stm32-v0.6.0)
// SHA-256: d08e71157819c5fbfa51eaea432bd8dcf8936c249015fef8b01b3e8411c92745
// License: MIT OR Apache-2.0
// Changes: PB7 -> PA5: Nucleo-64 LD2 is on PA5.
// Use the board init helper for 180 MHz SYSCLK from the HSI PLL,
// with APB1 /4 and APB2 /2, in place of the default clocks.
#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_stm32::gpio::{Level, Output, Speed};
use embassy_time::Timer;
use {defmt_rtt as _, panic_probe as _};

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = essiun_test_fw_f446_embassy::init();
    info!("Hello World!");

    let mut led = Output::new(p.PA5, Level::High, Speed::Low);

    loop {
        info!("high");
        led.set_high();
        Timer::after_millis(300).await;

        info!("low");
        led.set_low();
        Timer::after_millis(300).await;
    }
}
