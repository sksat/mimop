#![no_std]
#![no_main]
use embassy_stm32::usart::{HalfDuplexReadback, Uart};
use {defmt_rtt as _, panic_probe as _};
#[cortex_m_rt::entry]
fn main() -> ! {
    let p = embassy_stm32::init(Default::default());
    let mut uart = Uart::new_blocking_half_duplex(
        p.USART3,
        p.PD8,
        Default::default(),
        HalfDuplexReadback::Readback,
    )
    .unwrap();
    uart.blocking_write(b"H").unwrap();
    let mut buf = [0];
    uart.blocking_read(&mut buf).unwrap();
    uart.blocking_write(&buf).unwrap();
    loop {
        cortex_m::asm::wfi();
    }
}
