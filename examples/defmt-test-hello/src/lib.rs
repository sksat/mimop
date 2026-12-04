#![no_std]
use core::panic::PanicInfo;
use cortex_m as _;
use cortex_m_semihosting::debug;

#[defmt::panic_handler]
fn defmt_panic() -> ! {
    debug::exit(debug::EXIT_FAILURE);
    loop {}
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    defmt::error!("panic: {}", defmt::Display2Format(info));
    debug::exit(debug::EXIT_FAILURE);
    loop {}
}
