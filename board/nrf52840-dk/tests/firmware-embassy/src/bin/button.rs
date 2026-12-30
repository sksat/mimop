#![no_std]
#![no_main]

use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_nrf::gpio::{Input, Level, Output, OutputDrive, Pull};
use panic_probe as _;

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_nrf::init(Default::default());
    let mut led = Output::new(p.P0_13, Level::High, OutputDrive::Standard);
    let mut button = Input::new(p.P0_11, Pull::Up);
    loop {
        button.wait_for_low().await;
        led.set_low();
        defmt::info!("Button 1 pressed");
        button.wait_for_high().await;
        led.set_high();
    }
}
