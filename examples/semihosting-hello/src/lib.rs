#![no_std]
use core::panic::PanicInfo;
use cortex_m as _;
use cortex_m_semihosting::{debug, hprintln};

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    hprintln!("panic: {info}");
    debug::exit(debug::EXIT_FAILURE);
    loop {}
}

pub fn cmdline() {
    let mut buf = [0u8; 256];
    let mut args = [buf.as_mut_ptr() as usize, buf.len()];
    unsafe {
        cortex_m_semihosting::syscall(0x15, &mut args);
    }
    let len = args[1].min(buf.len());
    if let Ok(line) = core::str::from_utf8(&buf[..len]) {
        hprintln!("cmdline: {line}");
    }
}
