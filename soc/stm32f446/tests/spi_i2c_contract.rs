use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32f446::{
    Stm32f446Bus as Bus, Stm32f446System as System,
    chip::{F4Chip, Stm32f446 as Chip},
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId},
    spi::{SpiDeviceModel, SpiId},
};
const SPI_COUNT: usize = 4;
include!("../../stm32f411/tests/support/spi_i2c.rs");
#[test]
fn absent() {
    let mut b = Bus::new(None);
    for a in [0x40015000, 0x40006000] {
        assert!(b.read32(&(), a).is_err());
    }
}
