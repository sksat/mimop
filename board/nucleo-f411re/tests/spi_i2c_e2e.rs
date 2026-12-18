use essiun_nucleo_f411re::NucleoF411reSystem as Board;
use essiun_stm32f411::{
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId},
    spi::{SpiDeviceModel, SpiId},
};
include!("../../nucleo-f411re/tests/support/spi_i2c.rs");
