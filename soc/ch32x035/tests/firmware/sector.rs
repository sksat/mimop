#![no_std]
#![no_main]
use core::ptr::{read_volatile, write_volatile};
use panic_halt as _;
#[qingke_rt::entry]
fn main() -> ! {
    ch32_hal::init(Default::default());
    unsafe {
        let f = 0x40022000 as *mut u32;
        for k in [0x45670123, 0xcdef89ab] {
            write_volatile(f.add(1), k)
        }
        write_volatile(f.add(4), 0x8002);
        write_volatile(f.add(5), 0x0800a000);
        write_volatile(f.add(4), 0x8042);
        while read_volatile(f.add(3)) & 1 != 0 {}
        write_volatile(0x20003000 as *mut u32, read_volatile(f.add(3)));
    }
    loop {
        core::hint::spin_loop()
    }
}
