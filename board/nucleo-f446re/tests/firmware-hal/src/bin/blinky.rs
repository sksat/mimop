// Upstream: stm32f4xx-hal/examples/blinky.rs, tag v0.23.0 (b6bc8e3f7ffafbf94218bfda705f6bf71c5d241f).
// Upstream SHA-256: da789ddb3f4df083b0881b54fd317ee9a85dacb2e93d72fea1042b2bfbed04ae.
// Changes: GPIOC/PC13 -> GPIOA/PA5 (Nucleo LD2). Set 180 MHz SYSCLK via the HSI PLL instead of RCC defaults.
//! Blinks an LED

#![deny(unsafe_code)]
#![deny(warnings)]
#![no_main]
#![no_std]

use panic_halt as _;

use stm32f4xx_hal as hal;

use crate::hal::{pac, prelude::*};
use cortex_m_rt::entry;

#[entry]
fn main() -> ! {
    let p = pac::Peripherals::take().unwrap();

    let mut rcc = p.RCC.freeze(hal::rcc::Config::hsi().sysclk(180.MHz()));

    let gpioa = p.GPIOA.split(&mut rcc);
    let mut led = gpioa.pa5.into_push_pull_output();

    loop {
        for _ in 0..10_000 {
            led.set_high();
        }
        for _ in 0..10_000 {
            led.set_low();
        }
    }
}
