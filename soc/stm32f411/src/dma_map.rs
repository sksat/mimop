//! STM32F411 DMA request routing (RM0383 Tables 27 and 28).

use crate::{i2c::I2cId, spi::SpiId};

/// USART DMA request routing (RM0383 Tables 27 and 28).
pub fn dma_request_usart(
    controller: usize,
    stream: usize,
    channel: u32,
    direction: u32,
) -> Option<usize> {
    match (controller, stream, channel, direction) {
        (0, 5, 4, 0) | (0, 7, 6, 0) | (0, 6, 4, 1) => Some(1),
        (1, 2, 4, 0) | (1, 5, 4, 0) | (1, 7, 4, 1) => Some(0),
        (1, 1, 5, 0) | (1, 2, 5, 0) | (1, 6, 5, 1) | (1, 7, 5, 1) => Some(2),
        _ => None,
    }
}

/// ADC1 is on DMA2 streams 0 and 4, channel 0 (RM0383 Table 28).
pub fn dma_request_adc(controller: usize, stream: usize, channel: u32, direction: u32) -> bool {
    controller == 1 && (stream == 0 || stream == 4) && channel == 0 && direction == 0
}

#[derive(Clone, Copy)]
pub enum SerialRequest {
    Spi(SpiId),
    I2c(I2cId),
}
impl SerialRequest {
    pub fn dr(self) -> u32 {
        match self {
            Self::Spi(id) => id.base() + crate::spi::reg::DR,
            Self::I2c(id) => id.base() + crate::i2c::reg::DR,
        }
    }
}

/// RM0383 Tables 27–28 and RM0390 Tables 28–29.
/// metapac 21 omits SPI4 on F446RE. F446VE includes the die-level routes.
pub fn dma_request_spi_i2c(
    controller: usize,
    stream: usize,
    channel: u32,
    direction: u32,
    f411: bool,
) -> Option<SerialRequest> {
    use SerialRequest::*;
    Some(match (controller, stream, channel, direction) {
        (0, 0 | 5, 1, 0) | (0, 6 | 7, 1, 1) => I2c(I2cId::One),
        (0, 1, 0, 1) if f411 => I2c(I2cId::One),
        (0, 2 | 3, 7, 0) | (0, 7, 7, 1) => I2c(I2cId::Two),
        (0, 1, 1, 0) | (0, 2, 3, 0) | (0, 4, 3, 1) => I2c(I2cId::Three),
        (0, 5, 6, 1) if f411 => I2c(I2cId::Three),
        (1, 0 | 2, 3, 0) | (1, 3 | 5, 3, 1) => Spi(SpiId::One),
        (1, 2, 2, 1) if f411 => Spi(SpiId::One),
        (0, 3, 0, 0) | (0, 4, 0, 1) => Spi(SpiId::Two),
        (0, 0 | 2, 0, 0) | (0, 5 | 7, 0, 1) => Spi(SpiId::Three),
        (1, 4, 4, 0) if f411 => Spi(SpiId::Four),
        (1, 0, 4, 0) | (1, 3, 5, 0) | (1, 1, 4, 1) | (1, 4, 5, 1) => Spi(SpiId::Four),
        (1, 3, 2, 0) | (1, 5, 7, 0) | (1, 4, 2, 1) | (1, 5, 5, 1) | (1, 6, 7, 1) if f411 => {
            Spi(SpiId::Five)
        }
        _ => return None,
    })
}
