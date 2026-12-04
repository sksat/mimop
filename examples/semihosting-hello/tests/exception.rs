#![no_std]
#![no_main]
use core::sync::atomic::{AtomicBool, Ordering};
use cortex_m_rt::entry;
use cortex_m_semihosting::{debug, hprintln};
use semihosting_hello as _;
static HANDLED: AtomicBool = AtomicBool::new(false);
#[no_mangle]
pub extern "C" fn DefaultHandler() {
    HANDLED.store(true, Ordering::SeqCst);
}
#[entry]
fn main() -> ! {
    unsafe {
        core::ptr::write_volatile(0xE000_E100 as *mut u32, 1);
        core::ptr::write_volatile(0xE000_E200 as *mut u32, 1);
    }
    while !HANDLED.load(Ordering::SeqCst) {}
    hprintln!("exception handler ran");
    debug::exit(debug::EXIT_SUCCESS);
    loop {}
}
