// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]

use ch32_hal::{
    gpio::{Input, Level, Output, Pull},
    rcc,
    usart::Uart,
    Config,
};
use embassy_executor::Spawner;
use embassy_time::Instant;
use panic_halt as _;

#[embassy_executor::main(entry = "qingke_rt::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = Config::default();
    config.rcc = rcc::Config::SYSCLK_FREQ_48MHZ_HSI;
    let p = ch32_hal::init(config);
    let mut led = Output::new(p.PA4, Level::High, Default::default());
    let button = Input::new(p.PB12, Pull::None);
    let uart = Uart::new_blocking::<0>(p.USART1, p.PB11, p.PB10, Default::default()).unwrap();
    let (mut tx, mut rx) = uart.split();
    tx.blocking_write(b"XIAO\r\n").unwrap();
    let start = Instant::now();
    let mut manual = false;
    loop {
        let pressed = button.is_low();
        // The first press switches from blinking to following R.
        manual |= pressed;
        if pressed || (!manual && start.elapsed().as_millis() / 100 % 2 == 1) {
            led.set_low();
        } else {
            led.set_high();
        }
        if let Ok(byte) = rx.nb_read() {
            tx.blocking_write(&[byte]).unwrap();
        }
    }
}
