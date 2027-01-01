//! RM0351 §11 DMA1 and DMA2 request mapping. CxS=0 is a real selection.
use crate::{i2c::I2cId, spi::SpiId, tim::TimId, usart::UsartId};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Sai(usize, usize),
    SpiTx(SpiId),
    SpiRx(SpiId),
    I2cTx(I2cId),
    I2cRx(I2cId),
    Dfsdm(usize),
    Adc1,
    Adc2,
    Adc3,
    Tx(UsartId),
    Rx(UsartId),
    Timer(TimId, u8),
}
impl Request {
    pub(crate) fn adc_index(self) -> Option<usize> {
        match self {
            Self::Adc1 => Some(0),
            Self::Adc2 => Some(1),
            Self::Adc3 => Some(2),
            _ => None,
        }
    }
}
use mimop_stm32_common::ip::tim::dma_request::{COM, TRIG};
pub const UP: u8 = 1;
const CC1: u8 = 1 << 1;
const CC2: u8 = 1 << 2;
const CC3: u8 = 1 << 3;
const CC4: u8 = 1 << 4;
pub const IRQ: [[usize; 7]; 2] = [[11, 12, 13, 14, 15, 16, 17], [56, 57, 58, 59, 60, 68, 69]];
/// Engine indices are zero based. Table coordinates follow the manual.
pub fn request(controller: usize, channel: usize, selection: u8) -> Option<Request> {
    use {I2cId::*, Request::*, SpiId::*, TimId::*, UsartId::*};
    Some(match (controller + 1, channel + 1, selection) {
        (1, 6 | 7, 1) | (2, 3 | 4, 1) => Sai(1, usize::from(matches!(channel + 1, 4 | 7))),
        (2, 1 | 2 | 6 | 7, 1) => Sai(0, usize::from(matches!(channel + 1, 2 | 7))),
        (1, 2, 1) | (2, 3, 4) => SpiRx(Spi1),
        (1, 3, 1) | (2, 4, 4) => SpiTx(Spi1),
        (1, 4, 1) => SpiRx(Spi2),
        (1, 5, 1) => SpiTx(Spi2),
        (2, 1, 3) => SpiRx(Spi3),
        (2, 2, 3) => SpiTx(Spi3),
        (1, 2, 3) => I2cTx(I2c3),
        (1, 3, 3) => I2cRx(I2c3),
        (1, 4, 3) => I2cTx(I2c2),
        (1, 5, 3) => I2cRx(I2c2),
        (1, 6, 3) | (2, 7, 5) => I2cTx(I2c1),
        (1, 7, 3) | (2, 6, 5) => I2cRx(I2c1),
        (1, 4..=7, 0) => Dfsdm(channel - 3),
        (1, 1, 0) | (2, 3, 0) => Adc1,
        (1, 2, 0) | (2, 4, 0) => Adc2,
        (1, 3, 0) | (2, 5, 0) => Adc3,
        (1, 2, 2) => Tx(Usart3),
        (1, 3, 2) => Rx(Usart3),
        (1, 4, 2) | (2, 6, 2) => Tx(Usart1),
        (1, 5, 2) | (2, 7, 2) => Rx(Usart1),
        (1, 6, 2) => Rx(Usart2),
        (1, 7, 2) => Tx(Usart2),
        (2, 1, 2) => Tx(Uart5),
        (2, 2, 2) => Rx(Uart5),
        (2, 3, 2) => Tx(Uart4),
        (2, 5, 2) => Rx(Uart4),
        (2, 6, 4) => Tx(Lpuart1),
        (2, 7, 4) => Rx(Lpuart1),
        // The engine emits update and capture/compare pulses only, not TRIG or COM.
        (1, 2, 7) => Timer(One, CC1),
        (1, 3, 7) => Timer(One, CC2),
        (1, 4, 7) => Timer(One, CC4 | TRIG | COM),
        (1, 6, 7) => Timer(One, UP),
        (1, 7, 7) => Timer(One, CC3),
        (1, 5, 7) => Timer(Fifteen, CC1 | UP | TRIG | COM),
        (1, 3 | 6, 4) => Timer(Sixteen, CC1 | UP),
        (1, 1 | 7, 5) => Timer(Seventeen, CC1 | UP),
        (2, 1, 7) => Timer(Eight, CC3 | UP),
        (2, 2, 7) => Timer(Eight, CC4 | TRIG | COM),
        (2, 6, 7) => Timer(Eight, CC1),
        (2, 7, 7) => Timer(Eight, CC2),
        (1, 1, 4) => Timer(Two, CC3),
        (1, 2, 4) => Timer(Two, UP),
        (1, 5, 4) => Timer(Two, CC1),
        (1, 7, 4) => Timer(Two, CC2 | CC4),
        (1, 2, 5) => Timer(Three, CC3),
        (1, 3, 5) => Timer(Three, CC4 | UP),
        (1, 6, 5) => Timer(Three, CC1 | TRIG),
        (1, 1, 6) => Timer(Four, CC1),
        (1, 4, 6) => Timer(Four, CC2),
        (1, 5, 6) => Timer(Four, CC3),
        (1, 7, 6) => Timer(Four, UP),
        (2, 1, 5) => Timer(Five, CC4 | TRIG),
        (2, 2, 5) => Timer(Five, CC3 | UP),
        (2, 4, 5) => Timer(Five, CC2),
        (2, 5, 5) => Timer(Five, CC1),
        (1, 3, 6) | (2, 4, 3) => Timer(Six, UP),
        (1, 4, 5) | (2, 5, 3) => Timer(Seven, UP),
        _ => return None,
    })
}
