#![no_std]
#![no_main]

use core::fmt::Write;
use panic_halt as _;
use rp2040_pac as pac;

struct UartWriter;

impl core::fmt::Write for UartWriter {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let uart = unsafe { &*pac::UART0::PTR };
        for byte in s.bytes() {
            while uart.uartfr().read().txff().bit_is_set() {}
            uart.uartdr().write(|w| unsafe { w.bits(byte as u32) });
        }
        Ok(())
    }
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = unsafe { pac::Peripherals::steal() };

    // Bring peripherals out of reset
    p.RESETS.reset().modify(|_, w| {
        w.io_bank0()
            .clear_bit()
            .pads_bank0()
            .clear_bit()
            .uart0()
            .clear_bit()
    });
    while !p.RESETS.reset_done().read().io_bank0().bit_is_set() {}
    while !p.RESETS.reset_done().read().pads_bank0().bit_is_set() {}
    while !p.RESETS.reset_done().read().uart0().bit_is_set() {}

    // Set GPIO 0-3 as SIO (for input reading)
    for pin in 0..4 {
        p.IO_BANK0
            .gpio(pin)
            .gpio_ctrl()
            .write(|w| unsafe { w.funcsel().bits(5) });
    }

    // GPIO25 as output (LED)
    p.IO_BANK0
        .gpio(25)
        .gpio_ctrl()
        .write(|w| unsafe { w.funcsel().bits(5) });
    p.SIO
        .gpio_oe_set()
        .write(|w| unsafe { w.bits(1 << 25) });

    // UART0 setup
    p.UART0.uartibrd().write(|w| unsafe { w.bits(67) });
    p.UART0.uartfbrd().write(|w| unsafe { w.bits(52) });
    p.UART0
        .uartlcr_h()
        .write(|w| unsafe { w.bits((0b11 << 5) | (1 << 4)) });
    p.UART0
        .uartcr()
        .write(|w| unsafe { w.bits(1 | (1 << 8)) });

    // Read GPIO input and report via UART
    let gpio_in = p.SIO.gpio_in().read().bits();
    let pins = gpio_in & 0xF; // lower 4 bits

    let _ = write!(UartWriter, "GPIO[3:0]={:04b}\r\n", pins);

    // Set LED based on GPIO0 input
    if pins & 1 != 0 {
        p.SIO
            .gpio_out_set()
            .write(|w| unsafe { w.bits(1 << 25) });
    }

    // Report done
    let _ = write!(UartWriter, "done\r\n");

    loop {
        cortex_m::asm::nop();
    }
}
