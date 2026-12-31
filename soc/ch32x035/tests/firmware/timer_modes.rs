#![no_std]
#![no_main]

use ch32_hal::timer::low_level::{CountingMode, Timer};
use core::ptr::{read_volatile, write_volatile};
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let timer = Timer::new(p.TIM1);
    timer.set_counting_mode(CountingMode::EdgeAlignedDown);
    unsafe {
        let reg = |offset: usize| (0x40012c00 + offset) as *mut u16;
        write_volatile(reg(44), 127);
        write_volatile(reg(48), 2);
        write_volatile(reg(20), 1);
        write_volatile(reg(16), 0);
        write_volatile(reg(0), read_volatile(reg(0)) | 8);
        timer.start();
        while read_volatile(reg(0)) & 1 != 0 {}
        write_volatile(0x20003000 as *mut u16, read_volatile(reg(36)));
        write_volatile(0x20003002 as *mut u16, read_volatile(reg(16)));
        write_volatile(reg(0), 0);
        write_volatile(reg(36), 0);
        let ch = ch32_hal::timer::Channel::Ch1;
        timer.set_dead_time_value(3);
        timer.enable_complementary_channel(ch, true);
        timer.set_moe(true);
        write_volatile(0x20003006 as *mut u16, read_volatile(reg(68)));
        write_volatile(0x20003008 as *mut u16, read_volatile(reg(32)));
        timer.enable_complementary_channel(ch, false);
        timer.set_moe(false);
        write_volatile(reg(24), 0x101);
        timer.set_input_capture_filter(
            ch32_hal::timer::Channel::Ch1,
            ch32_hal::pac::timer::vals::FilterValue::FCK_INT_N4,
        );
        write_volatile(reg(8), 3);
        timer.start();
        loop {
            write_volatile(0x20003004 as *mut u16, read_volatile(reg(36)));
        }
    }
}
