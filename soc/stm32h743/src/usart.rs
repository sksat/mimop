//! STM32H743.svd USART1 layout, including PRESC and the eight-entry FIFO.
//! UART4/5/7/8 omit synchronous mode and smartcard controls.
use crate::{
    memory_map::*,
    rcc::registers::{APB1LENR, APB1LRSTR, APB2ENR, APB2RSTR, APB4ENR, APB4RSTR},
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
    Lpuart1,
}

impl UsartId {
    pub const ALL: [Self; 9] = [
        Self::Usart1,
        Self::Usart2,
        Self::Usart3,
        Self::Uart4,
        Self::Uart5,
        Self::Usart6,
        Self::Uart7,
        Self::Uart8,
        Self::Lpuart1,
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
            LPUART1_BASE,
        ][self as usize]
    }

    pub const fn irq(self) -> usize {
        [37, 38, 39, 52, 53, 71, 82, 83, 142][self as usize]
    }

    pub const fn apb2(self) -> bool {
        matches!(self, Self::Usart1 | Self::Usart6)
    }

    pub(crate) fn gate(self) -> (u32, u32, u32) {
        if self == Self::Lpuart1 {
            return (APB4ENR, APB4RSTR, 8);
        }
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
            rounding: [0; 2],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Instance {
    pub id: UsartId,
    cpu: u64,
    kernel: u64,
    rounding: [u128; 2],
}

impl UsartV2Instance for Instance {
    // Firmware may configure UESM in Run. Reject an armed receiver at CStop entry.
    fn stop_wakeup(self) -> bool {
        true
    }
    fn capabilities(self) -> UsartV2Capabilities {
        if self.id == UsartId::Lpuart1 {
            return UsartV2Capabilities::LP;
        }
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

    fn end_burst(&mut self, rx: bool) {
        self.rounding[rx as usize] = 0;
    }
    fn frame_delay(&mut self, n: u64, d: u64, rx: bool) -> u64 {
        // Subtract the previous ceiling error so contiguous deadlines equal
        // ceil(total kernel cycles * CPU/kernel), including the TE idle frame.
        let error = &mut self.rounding[rx as usize];
        let num = (u128::from(n) * u128::from(self.cpu)).saturating_sub(*error);
        let den = u128::from(d) * u128::from(self.kernel);
        if self.id == UsartId::Lpuart1 {
            *error = (den - num % den) % den;
        }
        num.div_ceil(den) as u64
    }
}

impl KernelClock for Instance {
    fn set_ratio(&mut self, cpu_cycles: u64, kernel_cycles: u64) {
        if (self.cpu, self.kernel) != (cpu_cycles, kernel_cycles) {
            self.rounding = [0; 2];
        }
        self.cpu = cpu_cycles;
        self.kernel = kernel_cycles.max(1);
    }
}
impl Instance {
    pub(crate) fn ratio(self) -> (u64, u64) {
        (self.cpu, self.kernel)
    }
    pub(crate) fn valid(self, id: UsartId) -> bool {
        self.id == id
            && self.kernel != 0
            && self.cpu != 0
            && self
                .rounding
                .iter()
                .all(|&e| e < 256 * u128::from(self.kernel) && (id == UsartId::Lpuart1 || e == 0))
    }
}
