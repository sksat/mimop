//! USART IP engine lives in `mimop_stm32_common::ip::usart`; this module holds F411 instance data.
pub use mimop_stm32_common::ip::usart::*;
/// USART instance on the SoC bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UsartId {
    /// APB2 USART1.
    One,
    /// APB1 USART2.
    Two,
    /// APB2 USART6.
    Six,
}

impl UsartId {
    /// Bus order of modelled USARTs.
    pub const ALL: [Self; 3] = [Self::One, Self::Two, Self::Six];

    /// Index into the bus USART array.
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
            Self::Six => 2,
        }
    }

    /// Memory-mapped base address.
    pub const fn base(self) -> u32 {
        use crate::memory_map as map;
        match self {
            Self::One => map::USART1_BASE,
            Self::Two => map::USART2_BASE,
            Self::Six => map::USART6_BASE,
        }
    }

    /// RCC identity of the USART.
    pub const fn peripheral_id(self) -> crate::rcc::PeripheralId {
        use crate::rcc::PeripheralId;
        match self {
            Self::One => PeripheralId::Usart1,
            Self::Two => PeripheralId::Usart2,
            Self::Six => PeripheralId::Usart6,
        }
    }
}
