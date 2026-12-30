#![no_std]
#![no_main]
use panic_halt as _;
use stm32h7xx_hal::{pac, prelude::*, serial::config::Config};
#[cortex_m_rt::entry]
fn main() -> ! {
    let dp = pac::Peripherals::take().unwrap();
    let power = dp.PWR.constrain().freeze();
    let ccdr = dp
        .RCC
        .constrain()
        .sys_ck(160.MHz())
        .freeze(power, &dp.SYSCFG);
    let c = dp.GPIOC.split(ccdr.peripheral.GPIOC);
    let pins = (c.pc10.into_alternate(), c.pc11.into_alternate());
    let serial = dp
        .USART3
        .serial(
            pins,
            Config::default().halfduplex(true),
            ccdr.peripheral.USART3,
            &ccdr.clocks,
        )
        .unwrap();
    let (mut tx, _) = serial.split();
    nb::block!(tx.write(b'H')).unwrap();
    loop {
        cortex_m::asm::wfi();
    }
}
