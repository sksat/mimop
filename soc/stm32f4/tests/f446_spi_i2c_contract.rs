use mimop_core::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::{
    chip::F4Chip,
    f446::Stm32f446 as Chip,
    f446::Stm32f446Bus as Bus,
    f446::Stm32f446System as System,
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId},
    spi::{SpiDeviceModel, SpiId},
};
const SPI_COUNT: usize = 4;
include!("support/spi_i2c.rs");
#[test]
fn absent() {
    let mut b = Bus::new(None);
    for a in [0x40015000, 0x40006000] {
        assert!(b.read32(&(), a).is_err());
    }
}
