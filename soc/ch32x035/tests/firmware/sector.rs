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
        if read_volatile(f.add(8)) == u32::MAX {
            write_volatile(0x20003000 as *mut u32, read_volatile(f.add(3)));
            for index in [9, 2] {
                for k in [0x45670123, 0xcdef89ab] {
                    write_volatile(f.add(index), k)
                }
            }
            write_volatile(f.add(4), 0x220);
            write_volatile(f.add(4), 0x260);
            while read_volatile(f.add(3)) & 1 != 0 {}
            write_volatile(f.add(4), 0x90200);
            let options = 0x1ffff800 as *mut u32;
            for (i, v) in [0xff5aa5, 0xcb34ed12, 0xff00ff, 0xff10ef]
                .into_iter()
                .enumerate()
            {
                write_volatile(options.add(i), v);
                write_volatile(f.add(4), 0x50200);
            }
            write_volatile(f.add(5), options as u32);
            write_volatile(f.add(4), 0x10240);
            while read_volatile(f.add(3)) & 1 != 0 {}
            write_volatile(0xe000ed10 as *mut u32, 1 << 31);
        } else {
            write_volatile(0x20003004 as *mut u32, read_volatile(f.add(3)));
            write_volatile(0x20003008 as *mut u32, read_volatile(f.add(7)) >> 10);
        }
    }
    loop {
        core::hint::spin_loop()
    }
}
