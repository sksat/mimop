#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac as pac;

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = unsafe { pac::Peripherals::steal() };

    // Release IO_BANK0 and PADS_BANK0 from reset
    p.RESETS
        .reset()
        .modify(|_, w| w.io_bank0().clear_bit().pads_bank0().clear_bit());
    while !p.RESETS.reset_done().read().io_bank0().bit_is_set() {}
    while !p.RESETS.reset_done().read().pads_bank0().bit_is_set() {}

    // Set GPIO25 function to SIO (function 5)
    p.IO_BANK0.gpio(25)
        .gpio_ctrl()
        .write(|w| unsafe { w.funcsel().bits(5) });

    // Enable GPIO25 output via SIO
    p.SIO
        .gpio_oe_set()
        .write(|w| unsafe { w.bits(1 << 25) });

    // Set GPIO25 high (LED on)
    p.SIO
        .gpio_out_set()
        .write(|w| unsafe { w.bits(1 << 25) });

    loop {
        cortex_m::asm::nop();
    }
}
