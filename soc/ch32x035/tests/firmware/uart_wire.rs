#![no_std]
#![no_main]
use ch32_hal::usart::Uart;
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut uart =
        Uart::new_blocking_half_duplex::<0>(p.USART1, p.PB10, Default::default()).unwrap();
    uart.blocking_write(&[0x55]).unwrap();
    let mut byte = [0];
    uart.blocking_read(&mut byte).unwrap();
    uart.blocking_write(&[byte[0].wrapping_add(1)]).unwrap();
    loop {
        core::hint::spin_loop()
    }
}
