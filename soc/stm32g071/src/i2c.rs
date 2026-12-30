//! RM0444 I2C instances. Both APB enable banks share one PCLK.
use crate::{memory_map as m, rcc::reg as rcc};
pub use mimop_peripheral_ip::i2c_device::{I2cDeviceModel, I2cLink, I2cPort, I2cRoute};
pub use mimop_stm32_common::ip::i2c_v2::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum I2cId {
    I2c1,
    I2c2,
}
impl I2cId {
    pub const ALL: [Self; 2] = [Self::I2c1, Self::I2c2];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [m::I2C1_BASE, m::I2C2_BASE][self.index()]
    }
    pub const fn irq(self) -> u8 {
        [m::IRQ_I2C1, m::IRQ_I2C2][self.index()]
    }
    pub const fn gate(self) -> (u32, u8) {
        [(rcc::APBENR1, 21), (rcc::APBENR1, 22)][self.index()]
    }
}
pub type I2c = I2cV2;
