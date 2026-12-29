//! STM32H743/H753 revision V ADC (RM0433 §25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Adc12,
    Adc3,
}
impl Block {
    pub const fn gate(self) -> (u32, u32) {
        use crate::rcc::registers::*;
        match self {
            Self::Adc12 => (AHB1ENR, 5),
            Self::Adc3 => (AHB4ENR, 24),
        }
    }
}
