use mimop_nucleo_f446re::NucleoF446reSystem as Board;
use mimop_stm32f4::{
    gpio::PortId,
    i2c::{I2cComponent, I2cId},
    spi::{SpiComponent, SpiId},
};
include!("../../nucleo-f411re/tests/support/spi_i2c.rs");
