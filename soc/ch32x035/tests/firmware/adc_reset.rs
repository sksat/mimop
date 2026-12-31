#![no_std]
#![no_main]
use core::ptr::{read_volatile, write_volatile};
use panic_halt as _;
#[qingke_rt::entry]
fn main() -> ! {
    ch32_hal::init(Default::default());
    unsafe {
        let boots = 0x20003000 as *mut u32;
        let count = read_volatile(boots);
        write_volatile(boots, count + 1);
        if count == 0 {
            let r = 0x40021018 as *mut u32;
            write_volatile(r, read_volatile(r) | 512);
            for (a, v) in [
                (0x40012404, 0x800000u32),
                (0x40012424, 3000),
                (0x40012450, 0x1013),
                (0x40012408, 0x5e0001),
            ] {
                write_volatile(a as *mut u32, v);
            }
        }
    }
    loop {
        core::hint::spin_loop()
    }
}
