//! STM32F4 SPI instances in bus order.
pub use mimop_peripheral_ip::spi_device::{
    Attachment, SpiDeviceModel, SpiLinks, SpiPort, SpiRoute,
};
pub use mimop_stm32_common::ip::spi::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SpiId {
    One,
    Two,
    Three,
    Four,
    Five,
}
impl SpiId {
    pub const ALL: [Self; 5] = [Self::One, Self::Two, Self::Three, Self::Four, Self::Five];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [0x40013000, 0x40003800, 0x40003c00, 0x40013400, 0x40015000][self.index()]
    }
    pub const fn peripheral_id(self) -> crate::rcc::PeripheralId {
        use crate::rcc::PeripheralId;
        [
            PeripheralId::Spi1,
            PeripheralId::Spi2,
            PeripheralId::Spi3,
            PeripheralId::Spi4,
            PeripheralId::Spi5,
        ][self.index()]
    }
    pub const fn irq(self) -> usize {
        [35, 36, 51, 84, 85][self.index()]
    }
    pub const fn apb2(self) -> bool {
        matches!(self, Self::One | Self::Four | Self::Five)
    }
}

/// SCK, optional MOSI, optional MISO.
pub type SpiPads = (
    crate::gpio::Pad,
    Option<crate::gpio::Pad>,
    Option<crate::gpio::Pad>,
);
