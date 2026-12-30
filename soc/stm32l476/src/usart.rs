//! STM32L476.svd USART and LPUART field masks. No FIFO or PRESC.
use crate::{memory_map as m, rcc::reg::*};
pub use mimop_stm32_common::ip::usart_v2::*;
pub type Usart = UsartV2<UsartId>;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UsartId {
    Usart1,
    Usart2,
    Usart3,
    Lpuart1,
}
impl UsartId {
    pub const ALL: [Self; 4] = [Self::Usart1, Self::Usart2, Self::Usart3, Self::Lpuart1];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [
            m::USART1_BASE,
            m::USART2_BASE,
            m::USART3_BASE,
            m::LPUART1_BASE,
        ][self.index()]
    }
    pub const fn name(self) -> &'static str {
        ["USART1", "USART2", "USART3", "LPUART1"][self.index()]
    }
    pub const fn exti_mask(self) -> u32 {
        1 << [26, 27, 28, 31][self.index()]
    }
    pub const fn gate(self) -> (u32, u8) {
        [(APB2ENR, 14), (APB1ENR1, 17), (APB1ENR1, 18), (APB1ENR2, 0)][self.index()]
    }
}
impl UsartV2Instance for UsartId {
    fn stop_wakeup(self) -> bool {
        true
    }
    fn capabilities(self) -> UsartV2Capabilities {
        let mut cap = match self {
            Self::Lpuart1 => UsartV2Capabilities {
                fifo: false,
                cr1: 0x13ff7fff,
                cr2: 0xff0fb810,
                cr3: 0xf0f7c9,
                rqr: 14,
                presc: 0,
                ..UsartV2Capabilities::LP
            },
            _ => UsartV2Capabilities {
                fifo: false,
                cr1: 0x1fffffff,
                cr2: 0xffffff70,
                cr3: 0x1feffff,
                icr: 0x121b5f,
                presc: 0,
                ..UsartV2Capabilities::FULL
            },
        };
        cap.flow_control = true;
        cap
    }
}
