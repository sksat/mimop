#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac as pac;

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = unsafe { pac::Peripherals::steal() };

    // GPIO init for output on pins 0-7 and 25
    p.RESETS
        .reset()
        .modify(|_, w| w.io_bank0().clear_bit().pads_bank0().clear_bit());
    while !p.RESETS.reset_done().read().io_bank0().bit_is_set() {}
    while !p.RESETS.reset_done().read().pads_bank0().bit_is_set() {}

    for pin in 0..8 {
        p.IO_BANK0
            .gpio(pin)
            .gpio_ctrl()
            .write(|w| unsafe { w.funcsel().bits(5) });
    }
    p.IO_BANK0
        .gpio(25)
        .gpio_ctrl()
        .write(|w| unsafe { w.funcsel().bits(5) });

    let out_mask: u32 = 0xFF | (1 << 25);
    p.SIO.gpio_oe_set().write(|w| unsafe { w.bits(out_mask) });

    // Compute 100 / 7 = 14 remainder 2 using HW unsigned divider
    p.SIO.div_udividend().write(|w| unsafe { w.bits(100) });
    p.SIO.div_udivisor().write(|w| unsafe { w.bits(7) });

    // Read result (single-cycle, always ready)
    let quotient = p.SIO.div_quotient().read().bits();

    // Output quotient (14 = 0b00001110) on GPIO[7:0]
    // Set GPIO25 as "done" indicator
    p.SIO
        .gpio_out()
        .write(|w| unsafe { w.bits((quotient & 0xFF) | (1 << 25)) });

    loop {
        cortex_m::asm::nop();
    }
}
