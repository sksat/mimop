use mimop_core::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::{
    bus::Stm32f411Bus as Bus,
    chip::F4Chip,
    f411::Stm32f411 as Chip,
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId},
    spi::{SpiDeviceModel, SpiId},
    system::Stm32f411System as System,
};
const SPI_COUNT: usize = 5;
include!("support/spi_i2c.rs");
