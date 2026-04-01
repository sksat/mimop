//! RTT streaming test firmware: writes numbered messages in a loop.
//!
//! Outputs "msg 0\n", "msg 1\n", ..., "msg 9\n" then enters WFE.
//! Tests that the RTT ring buffer handles multiple sequential writes
//! and that the host can read all of them.

#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac as _;
use rtt_target::{rprintln, rtt_init_print};

#[cortex_m_rt::entry]
fn main() -> ! {
    rtt_init_print!();

    for i in 0..10 {
        rprintln!("msg {}", i);
    }

    loop {
        cortex_m::asm::wfe();
    }
}
