#![no_main]
#![no_std]
use cortex_m_rt::entry;
use panic_halt as _;
use stm32f4xx_hal::{
    dac::{DacOut, DacPin, dac},
    pac,
    prelude::*,
    rcc::Config,
};

#[entry]
fn main() -> ! {
    let dp = pac::Peripherals::take().unwrap();
    let mut rcc = dp.RCC.freeze(Config::hsi());
    let gpio = dp.GPIOA.split(&mut rcc);
    let pins = (gpio.pa4.into_analog(), gpio.pa5.into_analog());
    let (mut a, mut b) = dac(dp.DAC, pins, &mut rcc);
    a.enable();
    b.enable();
    a.set_value(1365);
    b.set_value(2730);
    loop {
        cortex_m::asm::wfi();
    }
}
