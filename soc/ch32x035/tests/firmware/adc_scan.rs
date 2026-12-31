#![no_std]
#![no_main]

use ch32_hal::adc::{Adc, SampleTime};
use core::ptr::write_volatile;
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let mut p = ch32_hal::init(Default::default());
    let mut adc = Adc::new(p.ADC1, Default::default());
    adc.configure_channel(&mut p.PA1, 1, SampleTime::CYCLES4);
    adc.configure_channel(&mut p.PA0, 2, SampleTime::CYCLES4);
    unsafe {
        let ahb = 0x40021014 as *mut u32;
        write_volatile(ahb, core::ptr::read_volatile(ahb) | 1);
        for (a, v) in [
            (0x4002000c, 4),
            (0x40020010, 0x4001244c),
            (0x40020014, 0x20003000),
            (0x40020008, 0x581),
            (0x4001242c, 1 << 20),
            (0x40012404, 0x500),
            (0x40012438, 15 << 15),
            (0x40012408, 0x5e0103),
        ] {
            write_volatile(a as *mut u32, v);
        }
        loop {
            write_volatile(
                0x20003008 as *mut u32,
                core::ptr::read_volatile(0x4001243c as *const u32),
            );
        }
    }
}
