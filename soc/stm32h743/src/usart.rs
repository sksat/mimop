//! STM32H743.svd USART1 layout, including PRESC and the eight-entry FIFO.
//! UART4/5/7/8 omit synchronous mode and smartcard controls.
use crate::{
    memory_map::*,
    rcc::registers::{APB1LENR, APB1LRSTR, APB2ENR, APB2RSTR},
};
pub use essiun_st_ip::usart_v2::*;
pub type Usart = UsartV2<Instance>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UsartId {
    Usart1,
    Usart2,
    Usart3,
    Uart4,
    Uart5,
    Usart6,
    Uart7,
    Uart8,
}

impl UsartId {
    pub const ALL: [Self; 8] = [
        Self::Usart1,
        Self::Usart2,
        Self::Usart3,
        Self::Uart4,
        Self::Uart5,
        Self::Usart6,
        Self::Uart7,
        Self::Uart8,
    ];
    pub const fn base(self) -> u32 {
        [
            USART1_BASE,
            USART2_BASE,
            USART3_BASE,
            UART4_BASE,
            UART5_BASE,
            USART6_BASE,
            UART7_BASE,
            UART8_BASE,
        ][self as usize]
    }

    pub const fn irq(self) -> usize {
        [37, 38, 39, 52, 53, 71, 82, 83][self as usize]
    }

    pub const fn apb2(self) -> bool {
        matches!(self, Self::Usart1 | Self::Usart6)
    }

    pub(crate) fn gate(self) -> (u32, u32, u32) {
        let bit = 1 << [4, 17, 18, 19, 20, 5, 30, 31][self as usize];
        if self.apb2() {
            (APB2ENR, APB2RSTR, bit)
        } else {
            (APB1LENR, APB1LRSTR, bit)
        }
    }

    pub(crate) fn instance(self) -> Instance {
        Instance {
            id: self,
            cpu: 1,
            kernel: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Instance {
    pub id: UsartId,
    cpu: u64,
    kernel: u64,
}

impl UsartV2Instance for Instance {
    fn capabilities(self) -> UsartV2Capabilities {
        let mut c = UsartV2Capabilities::FULL;
        if matches!(
            self.id,
            UsartId::Uart4 | UsartId::Uart5 | UsartId::Uart7 | UsartId::Uart8
        ) {
            c.cr2 &= !0xf09;
            c.cr3 &= !0x30;
        }
        c
    }

    fn cpu_ticks(self, ticks: u64) -> u64 {
        // Round only at the frame boundary, never before the last bit.
        (u128::from(ticks) * u128::from(self.cpu)).div_ceil(u128::from(self.kernel)) as u64
    }
}

impl KernelClock for Instance {
    fn set_ratio(&mut self, cpu_cycles: u64, kernel_cycles: u64) {
        self.cpu = cpu_cycles;
        self.kernel = kernel_cycles.max(1);
    }
}
impl Instance {
    pub(crate) fn valid(self, id: UsartId) -> bool {
        self.id == id && self.kernel != 0 && self.cpu != 0
    }
}
