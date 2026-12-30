//! USART v1 instances and F1-only writable fields (RM0008 Rev 21 §27.6).
pub use mimop_stm32_common::ip::usart::*;
/// USART instance on the SoC bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UsartId {
    /// APB2 USART1.
    One,
    /// APB1 USART2.
    Two,
    /// APB1 USART3.
    Three,
}

impl UsartId {
    /// Bus order of modelled USARTs.
    pub const ALL: [Self; 3] = [Self::One, Self::Two, Self::Three];

    /// Index into the bus USART array.
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
            Self::Three => 2,
        }
    }

    /// Memory-mapped base address.
    pub const fn base(self) -> u32 {
        use crate::memory_map as map;
        match self {
            Self::One => map::USART1_BASE,
            Self::Two => map::USART2_BASE,
            Self::Three => map::USART3_BASE,
        }
    }

    /// RCC identity of the USART.
    pub const fn peripheral_id(self) -> crate::rcc::PeripheralId {
        use crate::rcc::PeripheralId;
        match self {
            Self::One => PeripheralId::Usart1,
            Self::Two => PeripheralId::Usart2,
            Self::Three => PeripheralId::Usart3,
        }
    }
}

/// F1 has fixed 16x oversampling and no ONEBIT selection.
pub fn writable_mask(offset: u32) -> u32 {
    Usart::writable_mask(offset)
        & match offset {
            reg::CR1 => !bit::CR1_OVER8,
            reg::CR3 => !(1 << 11),
            _ => !0,
        }
}
