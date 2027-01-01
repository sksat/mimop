#![no_main]
#![no_std]
use cortex_m_rt::entry;
use panic_halt as _;
use stm32l4xx_hal::{prelude::*, serial::Serial, stm32};

#[entry]
fn main() -> ! {
    let p = stm32::Peripherals::take().unwrap();
    let mut flash = p.FLASH.constrain();
    let mut rcc = p.RCC.constrain();
    let mut pwr = p.PWR.constrain(&mut rcc.apb1r1);
    let mut gpio = p.GPIOA.split(&mut rcc.ahb2);
    let clocks = rcc.cfgr.freeze(&mut flash.acr, &mut pwr);
    let tx = gpio
        .pa0
        .into_alternate(&mut gpio.moder, &mut gpio.otyper, &mut gpio.afrl);
    let rx = gpio
        .pa1
        .into_alternate(&mut gpio.moder, &mut gpio.otyper, &mut gpio.afrl);
    let uart = Serial::uart4(p.UART4, (tx, rx), 115200.bps(), clocks, &mut rcc.apb1r1);
    let (mut tx, _) = uart.split();
    nb::block!(tx.write(0x55)).unwrap();
    loop {
        cortex_m::asm::wfi();
    }
}
