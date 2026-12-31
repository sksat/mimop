#![no_main]
#![no_std]

use hal::prelude::*;
use hal::spi::{Mode, Phase, Polarity};
use panic_halt as _;
use stm32f1xx_hal as hal;

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = hal::pac::Peripherals::take().unwrap();
    let mode = Mode {
        phase: Phase::CaptureOnFirstTransition,
        polarity: Polarity::IdleLow,
    };
    let mut rcc = p.RCC.constrain();
    let a = p.GPIOA.split(&mut rcc);
    let mut spi = p
        .SPI1
        .spi_slave::<hal::gpio::PushPull, hal::gpio::Floating>(
            (Some(a.pa5), Some(a.pa6), Some(a.pa7)),
            mode,
            &mut rcc,
        );
    spi.write_nonblocking(0x35).unwrap();
    let value = loop {
        if let Ok(v) = spi.read_nonblocking() {
            break v;
        }
    };
    spi.write_nonblocking(value).unwrap();
    loop {
        cortex_m::asm::nop();
    }
}
