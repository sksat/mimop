//! RTT test firmware: writes "Hello RTT!\n" via rtt-target.
//!
//! Uses rtt-target crate to set up RTT control block in SRAM and write
//! a message to the up channel. The essiun RTT E2E test reads this back.
//!
//! This firmware does NOT use rp2040-hal (to avoid critical-section conflict).
//! Uses cortex-m critical-section-single-core instead.

#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac as _; // Links device interrupt vectors
use rtt_target::{rprintln, rtt_init_print};

#[cortex_m_rt::entry]
fn main() -> ! {
    rtt_init_print!();
    rprintln!("Hello RTT!");

    loop {
        cortex_m::asm::wfe();
    }
}
