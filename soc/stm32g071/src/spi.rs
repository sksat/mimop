//! RM0444 SPI instances. Both APB enable banks share one PCLK.
use crate::{memory_map as m, rcc::reg as rcc};
pub use mimop_peripheral_ip::spi_device::{
    Attachment, SpiDeviceModel, SpiLinks, SpiPort, SpiRoute,
};
pub use mimop_stm32_common::ip::spi_v2::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SpiId {
    Spi1,
    Spi2,
}
impl SpiId {
    pub const ALL: [Self; 2] = [Self::Spi1, Self::Spi2];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [m::SPI1_BASE, m::SPI2_BASE][self.index()]
    }
    pub const fn irq(self) -> u8 {
        [m::IRQ_SPI1, m::IRQ_SPI2][self.index()]
    }
    pub const fn gate(self) -> (u32, u8) {
        [(rcc::APBENR2, 12), (rcc::APBENR1, 14)][self.index()]
    }
}
pub type Spi = SpiV2<SpiId>;
impl SpiV2Instance for SpiId {
    fn capabilities(self) -> SpiV2Capabilities {
        match self {
            Self::Spi1 => SpiV2Capabilities::I2S,
            Self::Spi2 => SpiV2Capabilities::BASIC,
        }
    }
}

pub type SpiPads = (
    crate::gpio::Pad,
    Option<crate::gpio::Pad>,
    Option<crate::gpio::Pad>,
);
