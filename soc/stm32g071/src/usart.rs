//! G071 USART instance capabilities (RM0444 USART implementation table).
pub use mimop_stm32_common::ip::usart_v2::*;
pub type Usart = mimop_stm32_common::ip::usart_v2::UsartV2<UsartId>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UsartId {
    Usart1,
    Usart2,
    Lpuart1,
    Usart3,
    Usart4,
}
impl UsartId {
    pub const ALL: [Self; 5] = [
        Self::Usart1,
        Self::Usart2,
        Self::Lpuart1,
        Self::Usart3,
        Self::Usart4,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Usart4 => "USART4",
            Self::Usart3 => "USART3",
            Self::Usart1 => "USART1",
            Self::Usart2 => "USART2",
            Self::Lpuart1 => "LPUART1",
        }
    }
    pub const fn index(self) -> usize {
        match self {
            Self::Usart4 => 4,
            Self::Usart3 => 3,
            Self::Usart1 => 0,
            Self::Usart2 => 1,
            Self::Lpuart1 => 2,
        }
    }
    pub const fn base(self) -> u32 {
        match self {
            Self::Usart4 => crate::memory_map::USART4_BASE,
            Self::Usart3 => crate::memory_map::USART3_BASE,
            Self::Usart1 => crate::memory_map::USART1_BASE,
            Self::Usart2 => crate::memory_map::USART2_BASE,
            Self::Lpuart1 => crate::memory_map::LPUART1_BASE,
        }
    }
    pub const fn gate(self) -> (u32, u8) {
        match self {
            Self::Usart4 => (crate::rcc::reg::APBENR1, 19),
            Self::Usart3 => (crate::rcc::reg::APBENR1, 18),
            Self::Usart1 => (crate::rcc::reg::APBENR2, 14),
            Self::Usart2 => (crate::rcc::reg::APBENR1, 17),
            Self::Lpuart1 => (crate::rcc::reg::APBENR1, 20),
        }
    }
}
impl UsartV2Instance for UsartId {
    fn stop_wakeup(self) -> bool {
        self.index() < 3
    }
    fn capabilities(self) -> UsartV2Capabilities {
        let mut cap = match self {
            Self::Lpuart1 => UsartV2Capabilities::LP,
            Self::Usart3 | Self::Usart4 => UsartV2Capabilities::BASIC,
            _ => UsartV2Capabilities::FULL,
        };
        cap.flow_control = true;
        cap
    }
}
