#![no_std]
#![no_main]
use ch32_hal::wdg::{IndependentWatchdog, WindowWatchdog};
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let flags = unsafe { core::ptr::read_volatile(0x40021024 as *const u32) };
    unsafe { core::ptr::write_volatile(0x20003000 as *mut u32, flags) }
    if flags & (1 << 29) == 0 {
        IndependentWatchdog::new(p.IWDG, 1000).unleash();
    } else {
        let _watchdog = WindowWatchdog::new(p.WWDG, 5000, 2000);
    }
    loop {
        core::hint::spin_loop()
    }
}
