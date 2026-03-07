#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac::{self as pac, interrupt};

#[interrupt]
fn TIMER_IRQ_0() {
    // Toggle LED (GPIO25) on each interrupt
    let sio = unsafe { &*pac::SIO::PTR };
    sio.gpio_out_xor().write(|w| unsafe { w.bits(1 << 25) });

    // Clear alarm0 interrupt
    let timer = unsafe { &*pac::TIMER::PTR };
    timer.intr().write(|w| unsafe { w.bits(1) });
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = unsafe { pac::Peripherals::steal() };

    // Release IO_BANK0 and PADS_BANK0 from reset
    p.RESETS
        .reset()
        .modify(|_, w| w.io_bank0().clear_bit().pads_bank0().clear_bit());
    while !p.RESETS.reset_done().read().io_bank0().bit_is_set() {}
    while !p.RESETS.reset_done().read().pads_bank0().bit_is_set() {}

    // Set GPIO25 function to SIO and enable output
    p.IO_BANK0.gpio(25)
        .gpio_ctrl()
        .write(|w| unsafe { w.funcsel().bits(5) });
    p.SIO
        .gpio_oe_set()
        .write(|w| unsafe { w.bits(1 << 25) });

    // Set GPIO25 high initially (LED on)
    p.SIO
        .gpio_out_set()
        .write(|w| unsafe { w.bits(1 << 25) });

    // Enable TIMER_IRQ_0 in NVIC
    unsafe {
        cortex_m::peripheral::NVIC::unmask(pac::Interrupt::TIMER_IRQ_0);
    }

    // Enable alarm0 interrupt in Timer
    p.TIMER.inte().modify(|_, w| w.alarm_0().set_bit());

    // Set alarm0 to fire at time = 2us
    p.TIMER.alarm0().write(|w| unsafe { w.bits(2) });

    loop {
        cortex_m::asm::nop();
    }
}
