#![no_std]
#![no_main]
use embassy_stm32::{
    bind_interrupts,
    exti::{self, ExtiInput},
    gpio::{Level, Output, Pull, Speed},
    interrupt,
};
use {defmt_rtt as _, panic_probe as _};
bind_interrupts!(struct Irqs {
    EXTI15_10 => exti::InterruptHandler<interrupt::typelevel::EXTI15_10>;
});
#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let p = embassy_stm32::init(Default::default());
    let mut led = Output::new(p.PB0, Level::Low, Speed::Low);
    let mut button = ExtiInput::new(p.PC13, p.EXTI13, Pull::None, Irqs);
    loop {
        button.wait_for_rising_edge().await;
        led.toggle();
        defmt::info!("Pressed!");
    }
}
