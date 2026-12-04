#![no_std]
#![no_main]
use cortex_m_rt::entry;
use cortex_m_semihosting::{debug, hprintln};
use semihosting_hello as _;
#[entry]
fn main() -> ! {
    hprintln!("intentional failure");
    debug::exit(debug::EXIT_FAILURE);
    loop {}
}
