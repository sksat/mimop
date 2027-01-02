// SPDX-License-Identifier: MPL-2.0
//! Lights the WS2812 of the XIAO CH32X035 blue. SysTick measures the pulses.
#![no_std]
#![no_main]

use ch32_hal::{
    gpio::{Level, Output},
    rcc, Config,
};
use panic_halt as _;

const GPIOB_BSHR: *mut u32 = 0x4001_0c10u32 as _;
const STK_CTLR: *mut u32 = 0xe000_f000u32 as _;
const STK_CNTL: *const u32 = 0xe000_f008u32 as _;
const DIN: u32 = 8;

/// One bit of 1.25 us at 48 MHz. A one is high for 0.75 us and a zero for 0.3 us.
fn send(bit: bool) {
    unsafe {
        let start = STK_CNTL.read_volatile();
        let wait = |ticks| while STK_CNTL.read_volatile().wrapping_sub(start) < ticks {};
        GPIOB_BSHR.write_volatile(1 << DIN);
        wait(if bit { 36 } else { 14 });
        GPIOB_BSHR.write_volatile(1 << (DIN + 16));
        wait(60);
    }
}

#[qingke_rt::entry]
fn main() -> ! {
    let mut config = Config::default();
    config.rcc = rcc::Config::SYSCLK_FREQ_48MHZ_HSI;
    let p = ch32_hal::init(config);
    let _pin = Output::new(p.PB8, Level::Low, Default::default());
    // Counts HCLK.
    unsafe { STK_CTLR.write_volatile(0b101) };
    let grb = 0x00_00ffu32;
    for i in (0..24).rev() {
        send(grb >> i & 1 != 0);
    }
    loop {
        core::hint::spin_loop();
    }
}
