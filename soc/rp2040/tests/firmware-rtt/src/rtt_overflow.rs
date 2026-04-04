//! RTT overflow test firmware: writes more data than the ring buffer can hold.
//!
//! Default rtt-target buffer is 1024 bytes. This firmware writes ~2KB
//! to test the ring buffer overflow behavior (NoBlockSkip mode by default).

#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac as _;
use rtt_target::{rprintln, rtt_init_print};

#[cortex_m_rt::entry]
fn main() -> ! {
    rtt_init_print!();

    // Write 100 lines of ~20 bytes each = ~2000 bytes, exceeding 1024 buffer
    for i in 0..100 {
        rprintln!("overflow line {:03}", i);
    }

    loop {
        cortex_m::asm::wfe();
    }
}
