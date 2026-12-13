#![no_std]

use embassy_stm32::gpio::{Level, Output, Speed};
use embassy_time::Timer;
use {defmt_rtt as _, panic_probe as _};

pub async fn blink(config: embassy_stm32::Config) -> ! {
    let p = embassy_stm32::init(config);
    let mut led = Output::new(p.PB0, Level::Low, Speed::Low);
    loop {
        led.set_high();
        defmt::info!("high");
        Timer::after_millis(10).await;
        led.set_low();
        defmt::info!("low");
        Timer::after_millis(10).await;
    }
}
