//! Medium-density SPI v1. No I2S or CR2.FRF.
use crate::rcc::{Clocks, PeripheralId};
pub use mimop_peripheral_ip::spi_device::{SpiDeviceModel, SpiLinks, SpiPort, SpiRoute};
pub type SpiPads = (
    crate::gpio::Pad,
    Option<crate::gpio::Pad>,
    Option<crate::gpio::Pad>,
);
pub use mimop_stm32_common::ip::spi::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SpiId {
    One,
    Two,
}
impl SpiId {
    pub const ALL: [Self; 2] = [Self::One, Self::Two];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [crate::memory_map::SPI1_BASE, crate::memory_map::SPI2_BASE][self.index()]
    }
    pub const fn peripheral_id(self) -> PeripheralId {
        [PeripheralId::Spi1, PeripheralId::Spi2][self.index()]
    }
    pub const fn irq(self) -> usize {
        35 + self.index()
    }
    /// One-based DMA1 channels (RX, TX), RM0008 Table 78.
    pub const fn dma_channels(self) -> (usize, usize) {
        [(2, 3), (4, 5)][self.index()]
    }
    pub(crate) fn divider(self, clocks: Clocks) -> u32 {
        if self == Self::One {
            return clocks.apb2_div;
        }
        clocks.apb1_div
    }
    pub(crate) fn controller(self) -> Spi {
        Spi::f103()
    }
}
