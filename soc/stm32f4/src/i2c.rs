//! STM32F4 I2C instances in bus order.
pub use mimop_peripheral_ip::i2c_device::{I2cDeviceModel, I2cLink, I2cPort, I2cRoute};
pub use mimop_stm32_common::ip::i2c::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum I2cId {
    One,
    Two,
    Three,
}
impl I2cId {
    pub const ALL: [Self; 3] = [Self::One, Self::Two, Self::Three];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [0x40005400, 0x40005800, 0x40005c00][self.index()]
    }
    pub const fn peripheral_id(self) -> crate::rcc::PeripheralId {
        use crate::rcc::PeripheralId;
        [PeripheralId::I2c1, PeripheralId::I2c2, PeripheralId::I2c3][self.index()]
    }
    pub const fn ev_irq(self) -> usize {
        [31, 33, 72][self.index()]
    }
    pub const fn er_irq(self) -> usize {
        self.ev_irq() + 1
    }
}
