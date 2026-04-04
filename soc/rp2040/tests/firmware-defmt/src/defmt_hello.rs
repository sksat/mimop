//! defmt test firmware: logs messages via defmt over RTT.
//!
//! Uses defmt + defmt-rtt to output structured log data. The essiun CLI
//! decodes this using defmt-decoder when --rtt is enabled.
//!
//! This is in a separate crate from firmware-rtt because defmt-rtt and
//! rtt-target cannot coexist in the same binary (both define the RTT
//! control block).

#![no_std]
#![no_main]

use defmt_rtt as _;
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
