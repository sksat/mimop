#![no_std]
#![no_main]
use ch32_hal::adc::{Adc, SampleTime};
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let mut p = ch32_hal::init(Default::default());
    let mut adc = Adc::new(p.ADC1, Default::default());
    let value = adc.convert(&mut p.PA0, SampleTime::CYCLES4);
    unsafe { core::ptr::write_volatile(0x20003000 as *mut u16, value) }
    loop {
        core::hint::spin_loop()
    }
}
