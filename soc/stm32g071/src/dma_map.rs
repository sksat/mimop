//! G0 DMAMUX IDs (RM0444, DMAMUX assignment of multiplexer inputs to resources).
pub const USART1_RX: u8 = 50;
pub const USART1_TX: u8 = 51;
pub const USART2_RX: u8 = 52;
pub const USART2_TX: u8 = 53;
pub const USART3_RX: u8 = 54;
pub const USART3_TX: u8 = 55;
pub const USART4_RX: u8 = 56;
pub const USART4_TX: u8 = 57;
pub const LPUART1_RX: u8 = 14;
pub const LPUART1_TX: u8 = 15;
pub fn usart_request(id: u8) -> Option<(usize, bool)> {
    match id {
        USART1_RX => Some((0, false)),
        USART1_TX => Some((0, true)),
        USART2_RX => Some((1, false)),
        USART2_TX => Some((1, true)),
        USART3_RX => Some((3, false)),
        USART3_TX => Some((3, true)),
        USART4_RX => Some((4, false)),
        USART4_TX => Some((4, true)),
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

// RM0444 Table 59.
pub const TIM1_CH1: u8 = 20;
pub const TIM1_CH2: u8 = 21;
pub const TIM1_CH3: u8 = 22;
pub const TIM1_CH4: u8 = 23;
pub const TIM1_UP: u8 = 25;
pub const TIM2_CH1: u8 = 26;
pub const TIM2_CH2: u8 = 27;
pub const TIM2_CH3: u8 = 28;
pub const TIM2_CH4: u8 = 29;
pub const TIM2_UP: u8 = 31;
pub const TIM3_CH1: u8 = 32;
pub const TIM3_CH2: u8 = 33;
pub const TIM3_CH3: u8 = 34;
pub const TIM3_CH4: u8 = 35;
pub const TIM3_UP: u8 = 37;
pub const TIM6_UP: u8 = 38;
pub const TIM7_UP: u8 = 39;
pub const TIM15_CH1: u8 = 40;
pub const TIM15_CH2: u8 = 41;
pub const TIM15_UP: u8 = 43;
pub const TIM16_CH1: u8 = 44;
pub const TIM16_UP: u8 = 46;
pub const TIM17_CH1: u8 = 47;
pub const TIM17_UP: u8 = 49;

pub fn timer_request(id: u8) -> Option<(usize, u8)> {
    use mimop_stm32_common::ip::tim::dma_request::{CC1, CC2, CC3, CC4, COM, TRIG, UP};
    let result = match id {
        24 => (0, TRIG | COM),
        30 => (1, TRIG),
        36 => (2, TRIG),
        42 => (6, TRIG | COM),
        45 => (7, COM),
        48 => (8, COM),
        TIM1_CH1 => (0, CC1),
        TIM1_CH2 => (0, CC2),
        TIM1_CH3 => (0, CC3),
        TIM1_CH4 => (0, CC4),
        TIM1_UP => (0, UP),
        TIM2_CH1 => (1, CC1),
        TIM2_CH2 => (1, CC2),
        TIM2_CH3 => (1, CC3),
        TIM2_CH4 => (1, CC4),
        TIM2_UP => (1, UP),
        TIM3_CH1 => (2, CC1),
        TIM3_CH2 => (2, CC2),
        TIM3_CH3 => (2, CC3),
        TIM3_CH4 => (2, CC4),
        TIM3_UP => (2, UP),
        TIM6_UP => (3, UP),
        TIM7_UP => (4, UP),
        TIM15_CH1 => (6, CC1),
        TIM15_CH2 => (6, CC2),
        TIM15_UP => (6, UP),
        TIM16_CH1 => (7, CC1),
        TIM16_UP => (7, UP),
        TIM17_CH1 => (8, CC1),
        TIM17_UP => (8, UP),
        _ => return None,
    };
    Some(result)
}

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
