//! RM0351 SPI instances and their dedicated NVIC lines.
use crate::{memory_map::*, rcc::reg::*};
pub use mimop_peripheral_ip::spi_device::{
    Attachment, SpiDeviceModel, SpiLinks, SpiPort, SpiRoute,
};
pub use mimop_stm32_common::ip::spi_v2::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SpiId {
    Spi1,
    Spi2,
    Spi3,
}
impl SpiId {
    pub const ALL: [Self; 3] = [Self::Spi1, Self::Spi2, Self::Spi3];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [SPI1_BASE, SPI2_BASE, SPI3_BASE][self.index()]
    }
    pub const fn name(self) -> &'static str {
        ["SPI1", "SPI2", "SPI3"][self.index()]
    }
    pub const fn gate(self) -> (u32, u8) {
        [(APB2ENR, 12), (APB1ENR1, 14), (APB1ENR1, 15)][self.index()]
    }
    pub const fn irq(self) -> usize {
        [35, 36, 51][self.index()]
    }
}

pub type Spi = SpiV2<SpiId>;
impl SpiV2Instance for SpiId {
    fn capabilities(self) -> SpiV2Capabilities {
        SpiV2Capabilities::BASIC
    }
}

pub type SpiPads = (
    crate::gpio::Pad,
    Option<crate::gpio::Pad>,
    Option<crate::gpio::Pad>,
);
