// Upstream: stm32f4xx-hal/examples/delay-timer-blinky.rs, tag v0.23.0 (b6bc8e3f7ffafbf94218bfda705f6bf71c5d241f).
// Upstream SHA-256: 445b7466f24ac1e86c10e958cbdf5a7dcee3812318bb7016c23590cca1fad4a1.
// Changes: HSE 25 MHz -> HSI (the Nucleo HSE is the 8 MHz ST-LINK MCO, UM1724 §6.7.1); GPIOC/PC13 -> GPIOA/PA5 (Nucleo LD2).
//! Demonstrate the use of a blocking `Delay` using TIM5 general-purpose timer.

#![deny(unsafe_code)]
#![allow(clippy::empty_loop)]
#![no_main]
#![no_std]

// Halt on panic
use panic_halt as _; // panic handler

use cortex_m_rt::entry;
use stm32f4xx_hal::{self as hal, rcc::Config};

use crate::hal::{pac, prelude::*};

#[entry]
fn main() -> ! {
    if let (Some(dp), Some(_cp)) = (
        pac::Peripherals::take(),
        cortex_m::peripheral::Peripherals::take(),
    ) {
        // Set up the system clock. We want to run at 48MHz for this one.
        let mut rcc = dp.RCC.freeze(Config::hsi().sysclk(48.MHz()));

        // Set up the LED. On the Nucleo-F411RE it's connected to pin PA5.
        let gpioa = dp.GPIOA.split(&mut rcc);
        let mut led = gpioa.pa5.into_push_pull_output();

        // Create a delay abstraction based on general-pupose 32-bit timer TIM5
        let mut delay = dp.TIM5.delay_us(&mut rcc);

        loop {
            // On for 1s, off for 3s.
            led.set_high();
            // Use `embedded_hal_02::DelayMs` trait
            delay.delay_ms(1000);
            led.set_low();
            // or use `fugit::ExtU32` trait
            delay.delay(3.secs());
        }
    }

    loop {}
}
