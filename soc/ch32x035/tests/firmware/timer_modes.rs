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
        let ahb = 0x40021014 as *mut u32;
        write_volatile(ahb, read_volatile(ahb) | 1);
        write_volatile(0x4002005c as *mut u32, 1);
        write_volatile(0x40020060 as *mut u32, 0x40012c2c);
        write_volatile(0x40020064 as *mut u32, 0x2000300c);
        write_volatile(0x40020058 as *mut u32, 0x501);
        timer.enable_update_dma(true);
        let _slave = Timer::new(p.TIM2);
        write_volatile(reg(4), 0x20);
        write_volatile(0x40000008 as *mut u16, 7);
        write_volatile(0x40000000 as *mut u16, 1);
        write_volatile(reg(0), read_volatile(reg(0)) | 8);
        timer.start();
        while read_volatile(reg(0)) & 1 != 0 {}
        write_volatile(
            0x20003010 as *mut u16,
            read_volatile(0x40000024 as *const u16),
        );
        write_volatile(0x20003000 as *mut u16, read_volatile(reg(36)));
        write_volatile(0x20003002 as *mut u16, read_volatile(reg(16)));
        write_volatile(0x40020058 as *mut u32, 0);
        write_volatile(0x4002005c as *mut u32, 1);
        write_volatile(0x40020060 as *mut u32, 0x20003014);
        write_volatile(0x40020064 as *mut u32, 0x2000300c);
        write_volatile(0x40020058 as *mut u32, 0xa11);
        write_volatile(reg(20), 1);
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
