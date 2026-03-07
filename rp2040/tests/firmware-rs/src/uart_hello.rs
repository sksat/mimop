#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac as pac;

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = unsafe { pac::Peripherals::steal() };

    // Bring UART0 out of reset
    p.RESETS.reset().modify(|_, w| w.uart0().clear_bit());
    while !p.RESETS.reset_done().read().uart0().bit_is_set() {}

    // Set baud rate: 115200 at 125MHz → IBRD=67, FBRD=52
    p.UART0.uartibrd().write(|w| unsafe { w.bits(67) });
    p.UART0.uartfbrd().write(|w| unsafe { w.bits(52) });

    // 8N1, enable FIFOs
    p.UART0
        .uartlcr_h()
        .write(|w| unsafe { w.bits((0b11 << 5) | (1 << 4)) }); // WLEN=8bit, FEN=1

    // Enable UART, TX
    p.UART0
        .uartcr()
        .write(|w| unsafe { w.bits(1 | (1 << 8)) }); // UARTEN | TXE

    // Send "Hello\n"
    for &byte in b"Hello\n" {
        // Wait until TX FIFO not full
        while p.UART0.uartfr().read().txff().bit_is_set() {}
        p.UART0.uartdr().write(|w| unsafe { w.bits(byte as u32) });
    }

    loop {
        cortex_m::asm::nop();
    }
}
