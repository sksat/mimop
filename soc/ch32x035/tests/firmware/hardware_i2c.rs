#![no_std]
#![no_main]
use ch32_hal::{i2c::I2c, time::Hertz};
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut bus = I2c::new_blocking(p.I2C1, p.PA10, p.PA11, Hertz::khz(100), Default::default());
    bus.blocking_write(0x50, &[3, 42]).unwrap();
    loop { core::hint::spin_loop() }
}
