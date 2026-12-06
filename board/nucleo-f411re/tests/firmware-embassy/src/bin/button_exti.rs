// Upstream: embassy/examples/stm32f4/src/bin/button_exti.rs
// Commit: 84444a19eb57d978e3c09fcdc8e60cdd7278eb03 (embassy-stm32-v0.6.0)
// SHA-256: cd5a4983a6df2093c8bd912f3c0190651dbe22dd5864822827d743df167fc99d
// License: MIT OR Apache-2.0
// Port change: Pull::Down -> Pull::None and rising/falling order reversed: Nucleo-64 B1 is externally pulled high and active low (UM1724).
#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_stm32::exti::{self, ExtiInput};
use embassy_stm32::gpio::Pull;
use embassy_stm32::{bind_interrupts, interrupt};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(
    pub struct Irqs{
        EXTI15_10 => exti::InterruptHandler<interrupt::typelevel::EXTI15_10>;
});

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());
    info!("Hello World!");

    let mut button = ExtiInput::new(p.PC13, p.EXTI13, Pull::None, Irqs);

    info!("Press the USER button...");

    loop {
        button.wait_for_falling_edge().await;
        info!("Pressed!");
        button.wait_for_rising_edge().await;
        info!("Released!");
    }
}
