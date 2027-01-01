#![no_main]
#![no_std]
use panic_halt as _;
use stm32f4xx_hal::{
    pac,
    prelude::*,
    rcc::{Config, Enable},
};

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = pac::Peripherals::take().unwrap();
    let mut rcc = p.RCC.freeze(Config::hsi());
    let pins = p.GPIOB.split(&mut rcc);
    let _rx = pins.pb8.into_alternate::<9>();
    let _tx = pins.pb9.into_alternate::<9>();
    pac::CAN1::enable(&mut rcc);
    // RM0390 §30.9.2. 16 MHz / (8 * 16 tq) = 125 kbit/s.
    let can = pac::CAN1::ptr().cast::<u32>().cast_mut();
    unsafe {
        can.write_volatile(1);
        while can.add(1).read_volatile() & 1 == 0 {}
        can.add(7).write_volatile(0x001c0007);
        can.write_volatile(0);
        while can.add(1).read_volatile() & 3 != 0 {}
        can.add(0x184 / 4).write_volatile(1);
        can.add(0x188 / 4).write_volatile(42);
        can.add(0x180 / 4).write_volatile((0x123 << 21) | 1);
    }
    loop {
        cortex_m::asm::wfi();
    }
}
