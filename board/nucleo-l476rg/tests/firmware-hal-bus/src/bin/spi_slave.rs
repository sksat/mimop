#![no_main]
#![no_std]

use embedded_hal::spi::{Mode, Phase, Polarity};
use hal::prelude::*;
use panic_halt as _;
use stm32l4xx_hal as hal;

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = hal::stm32::Peripherals::take().unwrap();
    let mode = Mode {
        phase: Phase::CaptureOnFirstTransition,
        polarity: Polarity::IdleLow,
    };
    use embedded_hal::spi::FullDuplex;
    let mut rcc = p.RCC.constrain();
    let mut a = p.GPIOA.split(&mut rcc.ahb2);
    let mut spi = hal::spi::Spi::spi1_slave(
        p.SPI1,
        (
            a.pa5
                .into_alternate(&mut a.moder, &mut a.otyper, &mut a.afrl),
            a.pa6
                .into_alternate(&mut a.moder, &mut a.otyper, &mut a.afrl),
            a.pa7
                .into_alternate(&mut a.moder, &mut a.otyper, &mut a.afrl),
        ),
        mode,
        &mut rcc.apb2,
    );
    spi.send(0x35).unwrap();
    let value = nb::block!(spi.read()).unwrap();
    spi.send(value).unwrap();
    loop {
        cortex_m::asm::nop();
    }
}
