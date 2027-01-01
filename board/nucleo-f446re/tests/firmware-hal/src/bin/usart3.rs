#![no_main]
#![no_std]
use cortex_m_rt::entry;
use panic_halt as _;
use stm32f4xx_hal::{pac, prelude::*, rcc::Config};

#[entry]
fn main() -> ! {
    let dp = pac::Peripherals::take().unwrap();
    let mut rcc = dp.RCC.freeze(Config::hsi());
    let gpio = dp.GPIOB.split(&mut rcc);
    let mut tx = dp.USART3.tx(gpio.pb10, 115200.bps(), &mut rcc).unwrap();
    core::fmt::Write::write_str(&mut tx, "U").unwrap();
    loop {
        cortex_m::asm::wfi();
    }
}
