// Upstream: stm32f1xx-hal/examples/serial-dma-tx.rs
// Tag: v0.11.0
// SHA-256: 0c642642362603e6ea206d1a2120c51291bc676e40ba17d1c77c29167aa25d55
// License: MIT OR Apache-2.0
// Port change: Remove debugger stops so transmission can finish unattended.
//! Serial interface DMA TX transfer test

#![deny(unsafe_code)]
#![allow(clippy::empty_loop)]
#![no_main]
#![no_std]

use panic_halt as _;

use cortex_m_rt::entry;
use stm32f1xx_hal::{
    pac,
    prelude::*,
    serial::{Config, Serial},
};

#[entry]
fn main() -> ! {
    let p = pac::Peripherals::take().unwrap();

    let mut rcc = p.RCC.constrain();

    let channels = p.DMA1.split(&mut rcc);

    let mut gpioa = p.GPIOA.split(&mut rcc);

    let tx = gpioa.pa9.into_alternate_push_pull(&mut gpioa.crh);
    let rx = gpioa.pa10;

    let serial = Serial::new(
        p.USART1,
        (tx, rx),
        Config::default().baudrate(9600.bps()),
        &mut rcc,
    );

    let tx = serial.tx.with_dma(channels.4);

    let (_, tx) = tx.write(b"The quick brown fox").wait();

    let (_, tx) = tx.write(b" jumps").wait();

    tx.write(b" over the lazy dog.").wait();

    loop {}
}
