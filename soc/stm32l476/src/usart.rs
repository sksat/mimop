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
    Uart4,
    Uart5,
}
impl UsartId {
    pub const ALL: [Self; 6] = [
        Self::Usart1,
        Self::Usart2,
        Self::Usart3,
        Self::Lpuart1,
        Self::Uart4,
        Self::Uart5,
    ];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [
            m::USART1_BASE,
            m::USART2_BASE,
            m::USART3_BASE,
            m::LPUART1_BASE,
            m::UART4_BASE,
            m::UART5_BASE,
        ][self.index()]
    }
    pub const fn name(self) -> &'static str {
        ["USART1", "USART2", "USART3", "LPUART1", "UART4", "UART5"][self.index()]
    }
    pub const fn exti_mask(self) -> u32 {
        1 << [26, 27, 28, 31, 29, 30][self.index()]
    }
    pub const fn gate(self) -> (u32, u8) {
        [
            (APB2ENR, 14),
            (APB1ENR1, 17),
            (APB1ENR1, 18),
            (APB1ENR2, 0),
            (APB1ENR1, 19),
            (APB1ENR1, 20),
        ][self.index()]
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
        if matches!(self, Self::Uart4 | Self::Uart5) {
            cap.cr1 &= !(1 << 27);
            cap.cr2 &= !0xf00;
            cap.cr3 &= !(bit::CR3_SCARCNT | bit::CR3_NACK | bit::CR3_SCEN | bit::CR3_TCBGTIE);
            cap.gtpr = 0xff;
            cap.rtor = 0xffffff;
            cap.icr &= !bit::ISR_EOBF;
        }
        cap.flow_control = true;
        cap
    }
}
