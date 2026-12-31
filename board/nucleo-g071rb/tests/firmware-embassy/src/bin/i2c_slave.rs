#![no_std]
#![no_main]
use embassy_stm32::i2c::{I2c, SlaveAddrConfig};
use {defmt_rtt as _, panic_probe as _};

embassy_stm32::bind_interrupts!(struct Irqs {
    I2C1 => embassy_stm32::i2c::EventInterruptHandler<embassy_stm32::peripherals::I2C1>;
});

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = embassy_stm32::init(Default::default());
    let mut bus = I2c::new_blocking(p.I2C1, p.PB6, p.PB7, Default::default())
        .into_slave_multimaster(SlaveAddrConfig::basic(0x28));
    loop {
        bus.blocking_listen().unwrap();
        bus.blocking_respond_to_read(&[0x35, 0x58]).unwrap();
    }
}
