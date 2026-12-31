#![no_std]
#![no_main]
use ch32_hal::{i2c::I2c, time::Hertz};
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut bus = I2c::new_blocking(p.I2C1, p.PA10, p.PA11, Hertz::khz(100), Default::default());
    bus.blocking_write(0x50, &[3, 42]).unwrap();
    let mut data = [0; 3];
    bus.blocking_write_read(0x50, &[3], &mut data).unwrap();
    unsafe { core::ptr::write_volatile(0x20003000 as *mut u8, data[0]) }
    loop {
        core::hint::spin_loop()
    }
}
