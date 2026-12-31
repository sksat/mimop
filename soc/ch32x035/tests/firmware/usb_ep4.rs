#![no_std]
#![no_main]
use ch32_hal::{pac, rcc};
use core::ptr::{read_volatile, write_volatile};
use panic_halt as _;
#[qingke_rt::entry]
fn main() -> ! {
    ch32_hal::init(ch32_hal::Config {
        rcc: rcc::Config::SYSCLK_FREQ_48MHZ_HSI,
        ..Default::default()
    });
    pac::RCC.ahbpcenr().modify(|w| w.set_usbfsen(true));
    unsafe {
        let usb = 0x40023400 as *mut u8;
        write_volatile(usb.add(16).cast::<u32>(), 0x3000);
        write_volatile(usb.add(12), 12);
        write_volatile(usb.add(48).cast::<u32>(), 0x000a0001);
        write_volatile(usb, 0x21);
        write_volatile(usb.add(1), 1);
        while read_volatile(usb.add(6)) & 2 == 0 {}
        write_volatile(
            0x20003080 as *mut u8,
            read_volatile(0x20003040 as *const u8),
        );
        write_volatile(usb.add(6), 2);
        while read_volatile(usb.add(5)) & 4 == 0 {}
        write_volatile(usb, 0xb1);
        while read_volatile(usb.add(5)) & 4 != 0 {}
        write_volatile(usb, 0x21);
    }
    loop {
        core::hint::spin_loop()
    }
}
