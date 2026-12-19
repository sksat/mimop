use crate::memory_map::*;
use crate::rcc::registers::*;
pub use essiun_peripheral_ip::spi_device::{SpiDeviceModel, SpiLinks, SpiPort, SpiRoute};
pub type SpiPads = (
    crate::gpio::Pad,
    Option<crate::gpio::Pad>,
    Option<crate::gpio::Pad>,
);
pub use essiun_st_ip::spi_v3::*;
pub type Spi = SpiV3<SpiId>;
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SpiId {
    Spi1,
    Spi2,
    Spi3,
    Spi4,
    Spi5,
    Spi6,
}
impl SpiId {
    pub const ALL: [Self; 6] = [
        Self::Spi1,
        Self::Spi2,
        Self::Spi3,
        Self::Spi4,
        Self::Spi5,
        Self::Spi6,
    ];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn name(self) -> &'static str {
        ["SPI1", "SPI2", "SPI3", "SPI4", "SPI5", "SPI6"][self.index()]
    }
    pub const fn base(self) -> u32 {
        [
            SPI1_BASE, SPI2_BASE, SPI3_BASE, SPI4_BASE, SPI5_BASE, SPI6_BASE,
        ][self.index()]
    }
    pub(crate) fn from_base(base: u32) -> Option<Self> {
        Some(match base {
            SPI1_BASE => Self::Spi1,
            SPI2_BASE => Self::Spi2,
            SPI3_BASE => Self::Spi3,
            SPI4_BASE => Self::Spi4,
            SPI5_BASE => Self::Spi5,
            SPI6_BASE => Self::Spi6,
            _ => return None,
        })
    }
    pub const fn gate(self) -> (u32, u32) {
        [
            (APB2ENR, 12),
            (APB1LENR, 14),
            (APB1LENR, 15),
            (APB2ENR, 13),
            (APB2ENR, 20),
            (APB4ENR, 5),
        ][self.index()]
    }
    pub const fn selector(self) -> (u32, u32) {
        [
            (D2CCIP1R, 12),
            (D2CCIP1R, 12),
            (D2CCIP1R, 12),
            (D2CCIP1R, 16),
            (D2CCIP1R, 16),
            (D3CCIPR, 28),
        ][self.index()]
    }
    pub const fn irq(self) -> usize {
        [35, 36, 51, 84, 85, 86][self.index()]
    }
    pub const fn dma_rx(self) -> u8 {
        [37, 39, 61, 83, 85, 11][self.index()]
    }
}
impl SpiV3Instance for SpiId {
    fn capabilities(self) -> SpiV3Capabilities {
        if self.index() < 3 {
            SpiV3Capabilities::FULL
        } else {
            SpiV3Capabilities::BASIC
        }
    }
}

/// DS12110 alternate functions for NSS on STM32H743ZI (LQFP144).
pub const NSS_PINS: &[(crate::gpio::PortId, usize, u32, SpiId)] = {
    use crate::gpio::PortId::*;
    use SpiId::*;
    &[
        (A, 4, 5, Spi1),
        (A, 15, 5, Spi1),
        (G, 10, 5, Spi1),
        (A, 11, 5, Spi2),
        (B, 4, 7, Spi2),
        (B, 9, 5, Spi2),
        (B, 12, 5, Spi2),
        (A, 4, 6, Spi3),
        (A, 15, 6, Spi3),
        (E, 4, 5, Spi4),
        (E, 11, 5, Spi4),
        (F, 6, 5, Spi5),
        (A, 4, 8, Spi6),
        (A, 15, 7, Spi6),
        (G, 8, 5, Spi6),
    ]
};
