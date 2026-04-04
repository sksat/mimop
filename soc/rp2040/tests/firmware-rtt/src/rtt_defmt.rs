//! defmt test firmware: logs a message via defmt over RTT.
//!
//! Uses defmt + defmt-rtt to output structured log data. The essiun CLI
//! decodes this using defmt-decoder.

#![no_std]
#![no_main]

extern crate defmt_rtt;

use panic_halt as _;
use rp2040_pac as _; // Links device interrupt vectors

#[cortex_m_rt::entry]
fn main() -> ! {
    defmt::info!("Hello defmt!");
    defmt::warn!("answer = {}", 42u32);

    loop {
        cortex_m::asm::wfe();
    }
}
