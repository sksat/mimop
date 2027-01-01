#![no_main]
#![no_std]
use panic_halt as _;
use stm32l4xx_hal::{can::Can, interrupt, prelude::*, stm32};

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = stm32::Peripherals::take().unwrap();
    let mut rcc = p.RCC.constrain();
    let mut gpio = p.GPIOA.split(&mut rcc.ahb2);
    let rx = gpio
        .pa11
        .into_alternate(&mut gpio.moder, &mut gpio.otyper, &mut gpio.afrh);
    let tx = gpio
        .pa12
        .into_alternate(&mut gpio.moder, &mut gpio.otyper, &mut gpio.afrh);
    let _can = Can::new(&mut rcc.apb1r1, p.CAN1, (tx, rx));
    // RM0351 §46. Leave the MSI at 4 MHz and accept only the request ID.
    let can = stm32::CAN1::ptr().cast::<u32>().cast_mut();
    unsafe {
        can.write_volatile(1);
        while can.add(1).read_volatile() & 1 == 0 {}
        can.add(7).write_volatile(0x001c0001);
        can.add(0x200 / 4).write_volatile(1);
        can.add(0x20c / 4).write_volatile(1);
        can.add(0x240 / 4).write_volatile(0x123 << 21);
        can.add(0x244 / 4).write_volatile(!0);
        can.add(0x21c / 4).write_volatile(1);
        can.add(0x200 / 4).write_volatile(0);
        can.add(5).write_volatile(2);
        cortex_m::peripheral::NVIC::unmask(stm32::Interrupt::CAN1_RX0);
        can.write_volatile(0);
    }
    loop {
        cortex_m::asm::wfi();
    }
}

#[interrupt]
fn CAN1_RX0() {
    let can = stm32::CAN1::ptr().cast::<u32>().cast_mut();
    unsafe {
        let word = can.add(0x1b8 / 4).read_volatile();
        can.add(3).write_volatile(32);
        can.add(0x184 / 4).write_volatile(1);
        can.add(0x188 / 4).write_volatile(word);
        can.add(0x180 / 4).write_volatile((0x456 << 21) | 1);
    }
}
