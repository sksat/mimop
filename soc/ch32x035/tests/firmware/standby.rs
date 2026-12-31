#![no_std]
#![no_main]
use core::ptr::{read_volatile, write_volatile};
use panic_halt as _;
#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut awu = ch32_hal::awu::Awu::new(p.AWU);
    unsafe {
        let gate = 0x4002101c as *mut u32;
        write_volatile(gate, read_volatile(gate) | 1 << 28);
        write_volatile(0x40007000 as *mut u32, 1026);
        write_volatile(0x40010404 as *mut u32, 1 << 27);
        write_volatile(0xe000ed10 as *mut u32, 12);
        awu.start(1000);
        write_volatile(0x40010400 as *mut u32, 0);
        core::arch::asm!("wfi");
        write_volatile(
            0x20003000 as *mut u32,
            read_volatile(0x40010414 as *const u32),
        );
    }
    loop {
        core::hint::spin_loop()
    }
}
