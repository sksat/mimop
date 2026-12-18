//! G0 DMAMUX IDs (RM0444, DMAMUX assignment of multiplexer inputs to resources).
pub const USART1_RX: u8 = 50;
pub const USART1_TX: u8 = 51;
pub const USART2_RX: u8 = 52;
pub const USART2_TX: u8 = 53;
pub const LPUART1_RX: u8 = 14;
pub const LPUART1_TX: u8 = 15;
pub fn usart_request(id: u8) -> Option<(usize, bool)> {
    match id {
        USART1_RX => Some((0, false)),
        USART1_TX => Some((0, true)),
        USART2_RX => Some((1, false)),
        USART2_TX => Some((1, true)),
        LPUART1_RX => Some((2, false)),
        LPUART1_TX => Some((2, true)),
        _ => None,
    }
}

use crate::{i2c::I2cId, spi::SpiId};
pub const I2C1_RX: u8 = 10;
pub const I2C1_TX: u8 = 11;
pub const I2C2_RX: u8 = 12;
pub const I2C2_TX: u8 = 13;
pub const SPI1_RX: u8 = 16;
pub const SPI1_TX: u8 = 17;
pub const SPI2_RX: u8 = 18;
pub const SPI2_TX: u8 = 19;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Serial {
    Spi(SpiId),
    I2c(I2cId),
}

pub fn serial_request(id: u8) -> Option<(Serial, bool)> {
    use Serial::*;
    match id {
        I2C1_RX | I2C1_TX => Some((I2c(I2cId::I2c1), id == I2C1_TX)),
        I2C2_RX | I2C2_TX => Some((I2c(I2cId::I2c2), id == I2C2_TX)),
        SPI1_RX | SPI1_TX => Some((Spi(SpiId::Spi1), id == SPI1_TX)),
        SPI2_RX | SPI2_TX => Some((Spi(SpiId::Spi2), id == SPI2_TX)),
        _ => None,
    }
}
