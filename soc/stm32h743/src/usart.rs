//! STM32H743.svd USART1 layout, including PRESC and the eight-entry FIFO.
//! UART4/5/7/8 omit synchronous mode and smartcard controls.
use crate::{
    memory_map::*,
    rcc::registers::{APB1LENR, APB1LRSTR, APB2ENR, APB2RSTR, APB4ENR, APB4RSTR},
};
pub use mimop_stm32_common::ip::usart_v2::*;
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
    // RM0433 §§48.8.9, 49.7.7 expose the inverted pad before CTSE.
    fn cts_at_reset(self) -> bool {
        true
    }
    // Firmware may configure UESM in Run. Reject an armed receiver at CStop entry.
    fn stop_wakeup(self) -> bool {
        true
    }
    fn capabilities(self) -> UsartV2Capabilities {
        if self.id == UsartId::Lpuart1 {
            return UsartV2Capabilities {
                flow_control: true,
                ..UsartV2Capabilities::LP
            };
        }
        let mut c = UsartV2Capabilities::FULL;
        c.flow_control = true;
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
                .all(|&e| e < 512 * u128::from(self.kernel) && (id == UsartId::Lpuart1 || e == 0))
    }
}

use crate::gpio::PortId;
use UsartId::*;
pub const CTS_PINS: &[(PortId, usize, u32, UsartId)] = &[
    (PortId::A, 11, 3, Lpuart1),
    (PortId::B, 0, 8, Uart4),
    (PortId::B, 15, 8, Uart4),
    (PortId::C, 9, 8, Uart5),
    (PortId::F, 9, 7, Uart7),
    (PortId::E, 10, 7, Uart7),
    (PortId::D, 14, 8, Uart8),
    (PortId::A, 11, 7, Usart1),
    (PortId::A, 0, 7, Usart2),
    (PortId::D, 3, 7, Usart2),
    (PortId::B, 13, 7, Usart3),
    (PortId::D, 11, 7, Usart3),
    (PortId::G, 13, 7, Usart6),
    (PortId::G, 15, 7, Usart6),
];
pub const RTS_PINS: &[(PortId, usize, u32, UsartId)] = &[
    (PortId::A, 12, 3, Lpuart1),
    (PortId::B, 14, 8, Uart4),
    (PortId::A, 15, 8, Uart4),
    (PortId::C, 8, 8, Uart5),
    (PortId::F, 8, 7, Uart7),
    (PortId::E, 9, 7, Uart7),
    (PortId::D, 15, 8, Uart8),
    (PortId::A, 12, 7, Usart1),
    (PortId::A, 1, 7, Usart2),
    (PortId::D, 4, 7, Usart2),
    (PortId::B, 14, 7, Usart3),
    (PortId::D, 12, 7, Usart3),
    (PortId::G, 8, 7, Usart6),
    (PortId::G, 12, 7, Usart6),
];

// DS12110 LQFP144. The final field selects the TX function before SWAP.
pub(crate) const DATA_PINS: &[(PortId, usize, u32, UsartId, bool)] = &[
    (PortId::A, 9, 3, Lpuart1, true),
    (PortId::A, 9, 7, Usart1, true),
    (PortId::B, 6, 8, Lpuart1, true),
    (PortId::B, 6, 7, Usart1, true),
    (PortId::B, 14, 4, Usart1, true),
    (PortId::A, 2, 7, Usart2, true),
    (PortId::D, 5, 7, Usart2, true),
    (PortId::B, 10, 7, Usart3, true),
    (PortId::C, 10, 7, Usart3, true),
    (PortId::D, 8, 7, Usart3, true),
    (PortId::A, 0, 8, Uart4, true),
    (PortId::A, 12, 6, Uart4, true),
    (PortId::B, 9, 8, Uart4, true),
    (PortId::C, 10, 8, Uart4, true),
    (PortId::D, 1, 8, Uart4, true),
    (PortId::B, 6, 14, Uart5, true),
    (PortId::B, 13, 14, Uart5, true),
    (PortId::C, 12, 8, Uart5, true),
    (PortId::C, 6, 7, Usart6, true),
    (PortId::G, 14, 7, Usart6, true),
    (PortId::A, 15, 11, Uart7, true),
    (PortId::B, 4, 11, Uart7, true),
    (PortId::E, 8, 7, Uart7, true),
    (PortId::F, 7, 7, Uart7, true),
    (PortId::E, 1, 8, Uart8, true),
    (PortId::A, 10, 3, Lpuart1, false),
    (PortId::A, 10, 7, Usart1, false),
    (PortId::B, 7, 8, Lpuart1, false),
    (PortId::B, 7, 7, Usart1, false),
    (PortId::B, 15, 4, Usart1, false),
    (PortId::A, 3, 7, Usart2, false),
    (PortId::D, 6, 7, Usart2, false),
    (PortId::B, 11, 7, Usart3, false),
    (PortId::C, 11, 7, Usart3, false),
    (PortId::D, 9, 7, Usart3, false),
    (PortId::A, 1, 8, Uart4, false),
    (PortId::A, 11, 6, Uart4, false),
    (PortId::B, 8, 8, Uart4, false),
    (PortId::C, 11, 8, Uart4, false),
    (PortId::D, 0, 8, Uart4, false),
    (PortId::B, 5, 14, Uart5, false),
    (PortId::B, 12, 14, Uart5, false),
    (PortId::D, 2, 8, Uart5, false),
    (PortId::C, 7, 7, Usart6, false),
    (PortId::G, 9, 7, Usart6, false),
    (PortId::A, 8, 11, Uart7, false),
    (PortId::B, 3, 11, Uart7, false),
    (PortId::E, 7, 7, Uart7, false),
    (PortId::F, 6, 7, Uart7, false),
    (PortId::E, 0, 8, Uart8, false),
];
