#![no_std]
#![no_main]
use ch32_hal::usart::{Config, DataBits, Parity, StopBits, Uart};
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut cfg = Config::default();
    cfg.parity = Parity::ParityEven;
    cfg.stop_bits = StopBits::STOP0P5;
    cfg.data_bits = DataBits::DataBits9;
    let mut uart = Uart::new_blocking::<0>(p.USART1, p.PB11, p.PB10, cfg).unwrap();
    uart.blocking_write(&[0x80, 0x80]).unwrap();
    loop {
        core::hint::spin_loop()
    }
}
