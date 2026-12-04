#![no_std]
#![no_main]
use cortex_m_rt::entry;
use cortex_m_semihosting::hprintln;
use semihosting_hello as _;
#[entry]
fn main() -> ! {
    hprintln!("halting now");
    cortex_m::asm::udf()
}
