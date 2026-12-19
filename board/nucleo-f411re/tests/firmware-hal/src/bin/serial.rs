// Upstream: stm32f4xx-hal/examples/serial.rs, tag v0.23.0 (b6bc8e3f7ffafbf94218bfda705f6bf71c5d241f).
// Upstream SHA-256: b7a5ad9d8d345d0bfc6d4abb72283c55c8edce780dc0713c4f24e486f31f2a91.
// Changes: HSE 25 MHz -> HSI (the Nucleo HSE is the 8 MHz ST-LINK MCO, UM1724 §6.7.1); USART1/PA9 -> USART2/PA2 (Nucleo ST-LINK VCP).
#![no_main]
#![no_std]

use panic_halt as _;

use cortex_m_rt::entry;
use stm32f4xx_hal::{self as hal, rcc::Config};

use crate::hal::{pac, prelude::*};

use core::fmt::Write; // for pretty formatting of the serial output

#[entry]
fn main() -> ! {
    let dp = pac::Peripherals::take().unwrap();

    let mut rcc = dp.RCC.freeze(Config::hsi());

    let gpioa = dp.GPIOA.split(&mut rcc);

    let mut delay = dp.TIM1.delay_ms(&mut rcc);

    // define RX/TX pins
    let tx_pin = gpioa.pa2;

    // configure serial
    // let mut tx = Serial::tx(dp.USART2, tx_pin, 9600.bps(), &mut rcc).unwrap();
    // or
    let mut tx = dp.USART2.tx(tx_pin, 9600.bps(), &mut rcc).unwrap();

    let mut value: u8 = 0;

    loop {
        // print some value every 500 ms, value will overflow after 255
        writeln!(tx, "value: {value:02}\r").unwrap();
        value = value.wrapping_add(1);
        delay.delay(2.secs());
    }
}
