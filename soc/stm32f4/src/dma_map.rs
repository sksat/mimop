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
    Sai(usize, usize),
    Spdif(bool),
    I2sExt(SpiId),
    I2c(I2cId),
}
impl SerialRequest {
    pub fn dr(self) -> u32 {
        match self {
            Self::Sai(i, j) => 0x40015820 + 1024 * i as u32 + 32 * j as u32,
            Self::Spdif(control) => 0x40004010 + 4 * u32::from(control),
            Self::I2sExt(id) => {
                if matches!(id, SpiId::Two) {
                    0x4000340c
                } else {
                    0x4000400c
                }
            }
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
        (1, 1 | 3, 0, 0 | 1) if !f411 => Sai(0, 0),
        (1, 5, 0, 0 | 1) | (1, 4, 1, 0 | 1) if !f411 => Sai(0, 1),
        (1, 4, 3, 0 | 1) if !f411 => Sai(1, 0),
        (1, 7, 0, 0 | 1) | (1, 6, 3, 0 | 1) if !f411 => Sai(1, 1),
        (0, 1 | 6, 0, 0) if !f411 => Spdif(stream == 6),
        (0, 3, 3, 0) | (0, 4, 2, 1) if f411 => I2sExt(SpiId::Two),
        (0, 0, 3, 0) | (0, 2, 2, 0) | (0, 5, 2, 1) if f411 => I2sExt(SpiId::Three),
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

// RM0383 Tables 27–28, RM0390 Tables 28–29. Grouped by stream and CHSEL
// from stm32f4xx-hal src/dma/traits/f4.rs (gpio-f411 and gpio-f446).
pub(crate) fn timer(
    has_tim8: bool,
    controller: usize,
    stream: usize,
    channel: u32,
) -> Option<(crate::tim::TimId, u8)> {
    use crate::tim::TimId::*;
    use mimop_stm32_common::ip::tim::dma_request::{CC1, CC2, CC3, CC4, COM, TRIG, UP};
    Some(match (controller, stream, channel) {
        // RM0390 tables 28 and 29.
        (0, 1, 7) if has_tim8 => (Six, UP),
        (0, 2 | 4, 1) if has_tim8 => (Seven, UP),
        (1, 2, 0) if has_tim8 => (Eight, CC1 | CC2 | CC3),
        (1, 1, 7) if has_tim8 => (Eight, UP),
        (1, 2, 7) if has_tim8 => (Eight, CC1),
        (1, 3, 7) if has_tim8 => (Eight, CC2),
        (1, 4, 7) if has_tim8 => (Eight, CC3),
        (1, 7, 7) if has_tim8 => (Eight, CC4 | TRIG | COM),
        (0, 0, 2) => (Four, CC1),
        (0, 0, 6) => (Five, CC3 | UP),
        (0, 1, 3) => (Two, CC3 | UP),
        (0, 1, 6) => (Five, CC4 | TRIG),
        (0, 2, 5) => (Three, CC4 | UP),
        (0, 2, 6) => (Five, CC1),
        (0, 3, 2) => (Four, CC2),
        (0, 3, 6) => (Five, CC4 | TRIG),
        (0, 4, 5) => (Three, CC1 | TRIG),
        (0, 4, 6) => (Five, CC2),
        (0, 5, 3) => (Two, CC1),
        (0, 5, 5) => (Three, CC2),
        (0, 6, 2) => (Four, UP),
        (0, 6, 3) => (Two, CC2 | CC4),
        (0, 6, 6) => (Five, UP),
        (0, 7, 2) => (Four, CC3),
        (0, 7, 3) => (Two, CC4 | UP),
        (0, 7, 5) => (Three, CC3),
        (1, 0, 6) => (One, TRIG),
        (1, 1, 6) => (One, CC1),
        (1, 2, 6) => (One, CC2),
        (1, 3, 6) => (One, CC1),
        (1, 4, 6) => (One, CC4 | TRIG | COM),
        (1, 5, 6) => (One, UP),
        (1, 6, 0) => (One, CC1 | CC2 | CC3),
        (1, 6, 6) => (One, CC3),
        _ => return None,
    })
}
