#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac::{self as pac, interrupt};

const INTERVAL_US: u32 = 10;

#[interrupt]
fn TIMER_IRQ_0() {
    let timer = unsafe { &*pac::TIMER::PTR };
    let sio = unsafe { &*pac::SIO::PTR };

    // Toggle LED
    sio.gpio_out_xor().write(|w| unsafe { w.bits(1 << 25) });

    // Clear interrupt
    timer.intr().write(|w| unsafe { w.bits(1) });

    // Re-arm alarm: current time + interval
    let now = timer.timerawl().read().bits();
    timer
        .alarm0()
        .write(|w| unsafe { w.bits(now + INTERVAL_US) });
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = unsafe { pac::Peripherals::steal() };

    // GPIO25 init
    p.RESETS
        .reset()
        .modify(|_, w| w.io_bank0().clear_bit().pads_bank0().clear_bit());
    while !p.RESETS.reset_done().read().io_bank0().bit_is_set() {}
    while !p.RESETS.reset_done().read().pads_bank0().bit_is_set() {}

    p.IO_BANK0
        .gpio(25)
        .gpio_ctrl()
        .write(|w| unsafe { w.funcsel().bits(5) });
    p.SIO.gpio_oe_set().write(|w| unsafe { w.bits(1 << 25) });

    // Enable TIMER_IRQ_0
    unsafe {
        cortex_m::peripheral::NVIC::unmask(pac::Interrupt::TIMER_IRQ_0);
    }

    // Enable alarm0 interrupt
    p.TIMER.inte().modify(|_, w| w.alarm_0().set_bit());

    // Set first alarm
    p.TIMER.alarm0().write(|w| unsafe { w.bits(INTERVAL_US) });

    loop {
        cortex_m::asm::nop();
    }
}
