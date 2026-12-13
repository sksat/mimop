#![no_std]
#![no_main]
use embassy_stm32::usart::Uart;
use {defmt_rtt as _, panic_probe as _};
#[cortex_m_rt::entry]
fn main() -> ! {
    let p = embassy_stm32::init(Default::default());
    let mut uart = Uart::new_blocking(p.USART3, p.PD9, p.PD8, Default::default()).unwrap();
    uart.blocking_write(b"hello\r\n").unwrap();
    defmt::info!("ready");
    let mut buf = [0];
    loop {
        uart.blocking_read(&mut buf).unwrap();
        uart.blocking_write(&buf).unwrap();
        defmt::info!("echo {}", buf[0]);
    }
}
