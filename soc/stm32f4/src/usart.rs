//! USART IP engine lives in `mimop_stm32_common::ip::usart`; this module holds F4 instance data.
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
    /// APB1 USART3.
    Three,
    /// APB1 UART4.
    Four,
    /// APB1 UART5.
    Five,
}

impl UsartId {
    #[cfg(test)]
    pub(crate) const F411: [Self; 3] = [Self::One, Self::Two, Self::Six];
    /// Bus order of modelled USARTs.
    pub const ALL: [Self; 6] = [
        Self::One,
        Self::Two,
        Self::Six,
        Self::Three,
        Self::Four,
        Self::Five,
    ];

    /// Index into the bus USART array.
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
            Self::Six => 2,
            Self::Three => 3,
            Self::Four => 4,
            Self::Five => 5,
        }
    }

    /// Memory-mapped base address.
    pub const fn base(self) -> u32 {
        use crate::memory_map as map;
        match self {
            Self::One => map::USART1_BASE,
            Self::Two => map::USART2_BASE,
            Self::Six => map::USART6_BASE,
            Self::Three => map::USART3_BASE,
            Self::Four => map::UART4_BASE,
            Self::Five => map::UART5_BASE,
        }
    }

    /// RCC identity of the USART.
    pub const fn peripheral_id(self) -> crate::rcc::PeripheralId {
        use crate::rcc::PeripheralId;
        match self {
            Self::One => PeripheralId::Usart1,
            Self::Two => PeripheralId::Usart2,
            Self::Six => PeripheralId::Usart6,
            Self::Three => PeripheralId::Usart3,
            Self::Four => PeripheralId::Uart4,
            Self::Five => PeripheralId::Uart5,
        }
    }
}
