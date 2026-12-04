#![no_std]
#![no_main]
use cortex_m_rt::entry;
use semihosting_hello as _;
#[entry]
fn main() -> ! {
    let block = [0x20026usize, 42];
    unsafe {
        cortex_m_semihosting::syscall(0x20, &block);
    }
    loop {}
}
