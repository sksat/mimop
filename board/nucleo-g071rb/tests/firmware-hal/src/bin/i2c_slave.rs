#![no_main]
#![no_std]
use panic_halt as _;
use stm32g0xx_hal::{
    i2c::{Config, blocking::I2cSlave},
    prelude::*,
    stm32,
};

#[cortex_m_rt::entry]
fn main() -> ! {
    let dp = stm32::Peripherals::take().unwrap();
    let mut rcc = dp.RCC.constrain();
    let b = dp.GPIOB.split(&mut rcc);
    let mut cfg = Config::with_timing(0x2020_151b);
    cfg.slave_address(0x28);
    let mut i2c = dp.I2C1.i2c(
        b.pb7.into_open_drain_output_in_state(PinState::High),
        b.pb6.into_open_drain_output_in_state(PinState::High),
        cfg,
        &mut rcc,
    );
    loop {
        i2c.slave_wait_addressed().unwrap();
        i2c.slave_write(&[0x35, 0x58]).unwrap();
    }
}
