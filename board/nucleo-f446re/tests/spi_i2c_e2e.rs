use essiun_nucleo_f446re::NucleoF446reSystem as Board;
use essiun_stm32f446::{
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId},
    spi::{SpiDeviceModel, SpiId},
};
include!("../../nucleo-f411re/tests/support/spi_i2c.rs");
