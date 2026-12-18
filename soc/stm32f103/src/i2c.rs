//! Medium-density I2C v1. No FLTR. F1 errata such as stuck BUSY are not modelled.
//! Devices connect directly to the instance without alternate-function pad checks.
use crate::rcc::{Clocks, PeripheralId};
pub use essiun_peripheral_ip::i2c_device::{I2cDeviceModel, I2cPort};
pub use essiun_st_ip::i2c::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum I2cId {
    One,
    Two,
}
impl I2cId {
    pub const ALL: [Self; 2] = [Self::One, Self::Two];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [crate::memory_map::I2C1_BASE, crate::memory_map::I2C2_BASE][self.index()]
    }
    pub const fn peripheral_id(self) -> PeripheralId {
        [PeripheralId::I2c1, PeripheralId::I2c2][self.index()]
    }
    pub const fn event_irq(self) -> usize {
        31 + 2 * self.index()
    }
    pub const fn error_irq(self) -> usize {
        self.event_irq() + 1
    }
    /// One-based DMA1 channels (RX, TX), RM0008 Table 78.
    pub const fn dma_channels(self) -> (usize, usize) {
        [(7, 6), (5, 4)][self.index()]
    }
    pub(crate) fn divider(self, clocks: Clocks) -> u32 {
        clocks.apb1_div
    }
    pub(crate) fn controller(self) -> I2c {
        I2c::new(false)
    }
}
