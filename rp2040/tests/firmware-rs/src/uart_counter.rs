#![no_std]
#![no_main]

use core::fmt::Write;
use panic_halt as _;
use rp2040_pac::{self as pac, interrupt};

static mut COUNTER: u32 = 0;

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

#[interrupt]
fn TIMER_IRQ_0() {
    let timer = unsafe { &*pac::TIMER::PTR };
    let sio = unsafe { &*pac::SIO::PTR };

    // Increment counter
    let count = unsafe {
        COUNTER += 1;
        COUNTER
    };

    // Toggle LED
    sio.gpio_out_xor().write(|w| unsafe { w.bits(1 << 25) });

    // Print counter to UART
    let _ = write!(UartWriter, "{}\r\n", count);

    // Clear interrupt and re-arm
    timer.intr().write(|w| unsafe { w.bits(1) });
    let now = timer.timerawl().read().bits();
    timer.alarm0().write(|w| unsafe { w.bits(now + 100) }); // 100us interval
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

    // GPIO25 as output (LED)
    p.IO_BANK0
        .gpio(25)
        .gpio_ctrl()
        .write(|w| unsafe { w.funcsel().bits(5) });
    p.SIO
        .gpio_oe_set()
        .write(|w| unsafe { w.bits(1 << 25) });

    // UART0 setup: 115200 baud at 125MHz
    p.UART0.uartibrd().write(|w| unsafe { w.bits(67) });
    p.UART0.uartfbrd().write(|w| unsafe { w.bits(52) });
    p.UART0
        .uartlcr_h()
        .write(|w| unsafe { w.bits((0b11 << 5) | (1 << 4)) });
    p.UART0
        .uartcr()
        .write(|w| unsafe { w.bits(1 | (1 << 8)) });

    // Print startup message
    let _ = write!(UartWriter, "start\r\n");

    // Enable timer IRQ
    unsafe {
        cortex_m::peripheral::NVIC::unmask(pac::Interrupt::TIMER_IRQ_0);
    }
    p.TIMER.inte().modify(|_, w| w.alarm_0().set_bit());
    p.TIMER
        .alarm0()
        .write(|w| unsafe { w.bits(100) }); // first alarm at 100us

    loop {
        cortex_m::asm::nop();
    }
}
