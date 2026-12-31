#![no_std]
#![no_main]
use core::ptr::{read_volatile, write_volatile};
use panic_halt as _;
#[qingke_rt::entry]
fn main() -> ! {
    ch32_hal::init(Default::default());
    unsafe {
        let r = 0x40021018 as *mut u32;
        write_volatile(r, read_volatile(r) | 0x4009);
        write_volatile(0x40010c04 as *mut u32, 0x44444fb4);
        let u = 0x40013800 as *mut u16;
        for (i, v) in [
            (4, 32),
            (12, 0x205),
            (10, 0x30),
            (8, 0x3800),
            (6, 0x340c),
            (2, 0x35),
        ] {
            write_volatile(u.add(i), v);
        }
        while read_volatile(u) & 64 == 0 {}
        write_volatile(0x20003000 as *mut u16, read_volatile(u));
        for (i, v) in [(6, 0), (8, 0), (10, 0), (12, 1), (10, 2), (6, 0x2004)] {
            write_volatile(u.add(i), v);
        }
        while read_volatile(u) & 32 == 0 {}
        write_volatile(0x20003002 as *mut u16, read_volatile(u.add(2)));
    }
    loop {
        core::hint::spin_loop()
    }
}
