#![no_std]
#![no_main]

use defmt::info;
use embassy_executor::Spawner;
use embassy_stm32::gpio::{Level, Output, Speed};
use embassy_time::Timer;
use {defmt_rtt as _, panic_probe as _};

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());
    let mut led = Output::new(p.PB0, Level::Low, Speed::Low);
    info!("Hello from Embassy!");

    loop {
        led.set_high();
        // The space keeps the source locations printed by probe-rs aligned with "LED off".
        info!("LED on ");
        Timer::after_millis(500).await;
        led.set_low();
        info!("LED off");
        Timer::after_millis(500).await;
    }
}
