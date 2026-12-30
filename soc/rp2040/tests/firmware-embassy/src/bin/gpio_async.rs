//! Wait for both GPIO edges with the stock Embassy thread executor and GPIO driver.
#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_rp::gpio::{Input, Pull};
use embassy_rp::uart::{Config, Uart};
use panic_halt as _;

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_rp::init(Default::default());
    let mut pin = Input::new(p.PIN_2, Pull::Down);
    let mut uart = Uart::new_blocking(p.UART0, p.PIN_0, p.PIN_1, Config::default());
    // Normally open button between GP3 and ground. GP2 clocks each sample.
    let button = Input::new(p.PIN_3, Pull::Up);
    let mut sample = |edge: &[u8]| {
        uart.blocking_write(edge).unwrap();
        uart.blocking_write(if button.is_low() {
            b"pressed\n"
        } else {
            b"released\n"
        })
        .unwrap();
    };
    sample(b"");
    loop {
        pin.wait_for_rising_edge().await;
        sample(b"rise\n");
        pin.wait_for_falling_edge().await;
        sample(b"fall\n");
    }
}
