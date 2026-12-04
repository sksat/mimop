//! Interrupt-driven BufferedUart: TX starts by pending UART0_IRQ, and a
//! short RX line completes only through the receive-timeout interrupt (the
//! RX trigger level is 7/8 of the FIFO).
#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_rp::bind_interrupts;
use embassy_rp::peripherals::UART0;
use embassy_rp::uart::{BufferedInterruptHandler, BufferedUart, Config};
use embedded_io_async::{Read, Write};
use panic_halt as _;

bind_interrupts!(struct Irqs {
    UART0_IRQ => BufferedInterruptHandler<UART0>;
});

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_rp::init(Default::default());
    let mut tx_buf = [0u8; 16];
    let mut rx_buf = [0u8; 16];
    let mut uart = BufferedUart::new(
        p.UART0,
        p.PIN_0,
        p.PIN_1,
        Irqs,
        &mut tx_buf,
        &mut rx_buf,
        Config::default(),
    );

    // Longer than both the 16-byte software buffer and the 32-byte FIFO.
    uart.write_all(b"buffered uart ready: type a line and it is echoed back\r\n")
        .await
        .unwrap();
    uart.flush().await.unwrap();

    let mut line = [0u8; 64];
    loop {
        let mut len = 0;
        while len < line.len() {
            let n = uart.read(&mut line[len..]).await.unwrap();
            len += n;
            if line[..len].contains(&b'\n') {
                break;
            }
        }
        for b in &mut line[..len] {
            b.make_ascii_uppercase();
        }
        uart.write_all(b"echo: ").await.unwrap();
        uart.write_all(&line[..len]).await.unwrap();
        uart.flush().await.unwrap();
    }
}
