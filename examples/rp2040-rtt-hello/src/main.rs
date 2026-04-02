#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_pac as _;
use rtt_target::{rprintln, rtt_init_print};

#[cortex_m_rt::entry]
fn main() -> ! {
    rtt_init_print!();
    rprintln!("Hello from essiun!");

    loop {
        cortex_m::asm::wfe();
    }
}
