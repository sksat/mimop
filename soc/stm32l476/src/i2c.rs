//! RM0351 I2C instances and their dedicated NVIC lines.
use crate::{memory_map::*, rcc::reg::*};
pub use mimop_peripheral_ip::i2c_device::{I2cDeviceModel, I2cLink, I2cPort, I2cRoute};
pub use mimop_stm32_common::ip::i2c_v2::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum I2cId {
    I2c1,
    I2c2,
    I2c3,
}
impl I2cId {
    pub const ALL: [Self; 3] = [Self::I2c1, Self::I2c2, Self::I2c3];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [I2C1_BASE, I2C2_BASE, I2C3_BASE][self.index()]
    }
    pub const fn name(self) -> &'static str {
        ["I2C1", "I2C2", "I2C3"][self.index()]
    }
    pub const fn gate(self) -> (u32, u8) {
        (APB1ENR1, 21 + self as u8)
    }
    pub const fn ev_irq(self) -> usize {
        [31, 33, 72][self.index()]
    }
    pub const fn er_irq(self) -> usize {
        self.ev_irq() + 1
    }
}

pub type I2c = I2cV2;
