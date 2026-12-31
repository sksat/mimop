#![no_std]
#![no_main]
use ch32_hal::usart::Uart;
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut uart = Uart::new_blocking_with_rtscts::<0>(
        p.USART1,
        p.PB11,
        p.PB10,
        p.PC17,
        p.PC16,
        Default::default(),
    )
    .unwrap();
    uart.blocking_write(&[0x55, 0xaa]).unwrap();
    loop {
        core::hint::spin_loop()
    }
}
