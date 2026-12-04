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
    // SYS_GET_CMDLINE writes the length back into args[1]; `syscall` takes
    // `&T`, which lets the compiler assume args is unchanged, so pass a raw
    // pointer instead.
    unsafe {
        cortex_m_semihosting::syscall1(
            cortex_m_semihosting::nr::GET_CMDLINE,
            args.as_mut_ptr() as usize,
        );
    }
    let len = args[1].min(buf.len());
    if let Ok(line) = core::str::from_utf8(&buf[..len]) {
        hprintln!("cmdline: {line}");
    }
}
