use crate::memory_map::*;
use crate::rcc::registers::*;
pub use essiun_peripheral_ip::i2c_device::{I2cDeviceModel, I2cPort, I2cRoute};
pub use essiun_st_ip::i2c_v2::*;
pub type I2c = I2cV2;
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum I2cId {
    I2c1,
    I2c2,
    I2c3,
    I2c4,
}
impl I2cId {
    pub const ALL: [Self; 4] = [Self::I2c1, Self::I2c2, Self::I2c3, Self::I2c4];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn name(self) -> &'static str {
        ["I2C1", "I2C2", "I2C3", "I2C4"][self.index()]
    }
    pub const fn base(self) -> u32 {
        [I2C1_BASE, I2C2_BASE, I2C3_BASE, I2C4_BASE][self.index()]
    }
    pub(crate) fn from_base(base: u32) -> Option<Self> {
        Some(match base {
            I2C1_BASE => Self::I2c1,
            I2C2_BASE => Self::I2c2,
            I2C3_BASE => Self::I2c3,
            I2C4_BASE => Self::I2c4,
            _ => return None,
        })
    }
    pub const fn gate(self) -> (u32, u32) {
        [(APB1LENR, 21), (APB1LENR, 22), (APB1LENR, 23), (APB4ENR, 7)][self.index()]
    }
    pub const fn selector(self) -> (u32, u32) {
        [(D2CCIP2R, 12), (D2CCIP2R, 12), (D2CCIP2R, 12), (D3CCIPR, 8)][self.index()]
    }
    pub const fn ev_irq(self) -> usize {
        [31, 33, 72, 95][self.index()]
    }
    pub const fn dma_rx(self) -> u8 {
        [33, 35, 73, 13][self.index()]
    }
    pub const fn er_irq(self) -> usize {
        self.ev_irq() + 1
    }
}
