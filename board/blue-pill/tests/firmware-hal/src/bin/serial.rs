// Upstream: stm32f1xx-hal/examples/serial.rs
// Tag: v0.11.0
// SHA-256: b3389f84be56eadf3b9e466caa614f090774f103088a1f1dc01d629961f9a215
// License: MIT OR Apache-2.0
// Port change: Remove debugger stops so transmission can finish unattended.
//! Serial interface loopback test
//!
//! You have to short the TX and RX pins to make this program work

#![allow(clippy::empty_loop)]
#![deny(unsafe_code)]
#![no_main]
#![no_std]

use panic_halt as _;

use nb::block;

use cortex_m_rt::entry;
use stm32f1xx_hal::{pac, prelude::*, serial::Config};

#[entry]
fn main() -> ! {
    let p = pac::Peripherals::take().unwrap();

    let mut rcc = p.RCC.constrain();

    let mut gpiob = p.GPIOB.split(&mut rcc);

    let tx = gpiob.pb10.into_alternate_push_pull(&mut gpiob.crh);
    let rx = gpiob.pb11;

    let mut serial = p
        .USART3
        .serial((tx, rx), Config::default().baudrate(115200.bps()), &mut rcc);

    let sent = b'X';
    block!(serial.tx.write_u8(sent)).unwrap();

    let received = block!(serial.rx.read()).unwrap();

    assert_eq!(received, sent);

    let (mut tx, mut rx) = serial.split();
    let received = block!(rx.read()).unwrap();
    block!(tx.write_u8(received)).unwrap();

    loop {}
}
