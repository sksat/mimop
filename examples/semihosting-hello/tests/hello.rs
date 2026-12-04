#![no_std]
#![no_main]
use cortex_m_rt::entry;
use cortex_m_semihosting::{debug, heprintln, hprintln};
use semihosting_hello as _;
#[entry]
fn main() -> ! {
    hprintln!("Hello from semihosting!");
    heprintln!("Hello on stderr!");
    semihosting_hello::cmdline();
    debug::exit(debug::EXIT_SUCCESS);
    loop {}
}
