// Upstream: embassy/examples/stm32l4/src/bin/blinky.rs
// Commit: 84444a19eb57d978e3c09fcdc8e60cdd7278eb03 (embassy-stm32-v0.6.0)
// SHA-256: 17ce5cf49bda58ce4eebd17adfe92b685bd49f079d41209c4cc831dccb01b016
// License: MIT OR Apache-2.0
// Changes: PB14 -> PA5 (LD2), optional 80 MHz PLL via board init.
#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_stm32::gpio::{Level, Output, Speed};
use embassy_time::Timer;
use {defmt_rtt as _, panic_probe as _};

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = essiun_test_fw_l476_embassy::init();
    info!("Hello World!");

    let mut led = Output::new(p.PA5, Level::High, Speed::Low);

    loop {
        led.set_high();
        Timer::after_millis(300).await;
        led.set_low();
        Timer::after_millis(300).await;
    }
}
