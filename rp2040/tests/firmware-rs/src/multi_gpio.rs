#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac as pac;

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = unsafe { pac::Peripherals::steal() };

    // Bring GPIO peripherals out of reset
    p.RESETS
        .reset()
        .modify(|_, w| w.io_bank0().clear_bit().pads_bank0().clear_bit());
    while !p.RESETS.reset_done().read().io_bank0().bit_is_set() {}
    while !p.RESETS.reset_done().read().pads_bank0().bit_is_set() {}

    // Configure GPIO 0, 1, 2, 25 as SIO
    for pin in [0, 1, 2, 25] {
        p.IO_BANK0.gpio(pin)
            .gpio_ctrl()
            .write(|w| unsafe { w.funcsel().bits(5) });
    }

    // Enable output on all four pins
    let pin_mask: u32 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 25);
    p.SIO.gpio_oe_set().write(|w| unsafe { w.bits(pin_mask) });

    // Set GPIO0 and GPIO25 high, leave GPIO1 and GPIO2 low
    p.SIO
        .gpio_out_set()
        .write(|w| unsafe { w.bits((1 << 0) | (1 << 25)) });

    // Toggle GPIO2 via XOR
    p.SIO
        .gpio_out_xor()
        .write(|w| unsafe { w.bits(1 << 2) });

    // Clear GPIO0
    p.SIO
        .gpio_out_clr()
        .write(|w| unsafe { w.bits(1 << 0) });

    // Final state: GPIO0=0, GPIO1=0, GPIO2=1, GPIO25=1

    loop {
        cortex_m::asm::nop();
    }
}
