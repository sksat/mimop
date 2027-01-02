//! RM0351 APB1 and APB2 timers.
use crate::{
    memory_map as m,
    rcc::reg::{APB1ENR1, APB2ENR},
};
pub use mimop_stm32_common::ip::tim::{TimCapabilities, TimInstance, reg, signal};
pub type Tim = mimop_stm32_common::ip::tim::Tim<TimId>;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TimId {
    Two,
    Three,
    Four,
    Five,
    Six,
    Seven,
    One,
    Eight,
    Fifteen,
    Sixteen,
    Seventeen,
}
impl TimId {
    pub const ALL: [Self; 11] = [
        Self::Two,
        Self::Three,
        Self::Four,
        Self::Five,
        Self::Six,
        Self::Seven,
        Self::One,
        Self::Eight,
        Self::Fifteen,
        Self::Sixteen,
        Self::Seventeen,
    ];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        match self {
            Self::One => m::TIM1_BASE,
            Self::Eight => m::TIM8_BASE,
            Self::Fifteen => m::TIM15_BASE,
            Self::Sixteen => m::TIM16_BASE,
            Self::Seventeen => m::TIM17_BASE,
            _ => m::TIM2_BASE + self as u32 * 1024,
        }
    }
    pub const fn number(self) -> u8 {
        [2, 3, 4, 5, 6, 7, 1, 8, 15, 16, 17][self.index()]
    }
    pub(crate) const fn gate(self) -> (u32, u8) {
        match self {
            Self::One => (APB2ENR, 11),
            Self::Eight => (APB2ENR, 13),
            Self::Fifteen => (APB2ENR, 16),
            Self::Sixteen => (APB2ENR, 17),
            Self::Seventeen => (APB2ENR, 18),
            _ => (APB1ENR1, self as u8),
        }
    }
    pub(crate) fn decode(address: u32) -> Option<Self> {
        let base = address & !1023;
        Self::ALL.into_iter().find(|id| id.base() == base)
    }
    /// Update vector for timers with split interrupts.
    pub const fn irq(self) -> usize {
        [28, 29, 30, 50, 54, 55, 25, 44, 24, 25, 26][self.index()]
    }
}
impl TimInstance for TimId {
    const EXTENDED_OUTPUTS: bool = true;
    fn signals(self, input: usize, option: u32, select: u32) -> u32 {
        use signal::*;
        let or = |bits: u32, other| if option & bits != 0 { other } else { PAD };
        let watchdogs = |adc: u32, field: u32| match field & 3 {
            0 => 0,
            n => watchdog(adc, n),
        };
        // RM0351 §§30.4.23–28, 31.4.22–25, 32.6.19, 32.7.17 and 32.7.19.
        match (self, input) {
            (Self::One | Self::Eight, 4) => match select {
                // The watchdogs are ORed with the pad.
                0 => {
                    PAD | watchdogs(if self == Self::One { 1 } else { 2 }, option)
                        | watchdogs(3, option >> 2)
                }
                1 => COMP1,
                2 => COMP2,
                _ => 0,
            },
            (Self::One, 0) => or(16, COMP1),
            (Self::Eight, 0) => or(16, COMP2),
            (Self::Two, 4) => match select {
                0 => or(2, LSE),
                1 => COMP1,
                2 => COMP2,
                _ => 0,
            },
            (Self::Two, 3) => or(12, option >> 2 & 3),
            (Self::Three, 4) => match select {
                0 => PAD,
                1 => COMP1,
                _ => 0,
            },
            (Self::Three, 0) => or(3, option & 3),
            (Self::Fifteen, 0) => or(1, LSE),
            (Self::Sixteen, 0) => {
                [PAD, LSI, LSE, RTC_WAKEUP, MSI, HSE_DIV, MCO1, 0][option as usize & 7]
            }
            (Self::Seventeen, 0) => [PAD, MSI, HSE_DIV, MCO1][option as usize & 3],
            (_, 0..=4) => PAD,
            _ => 0,
        }
    }
    fn linked_input(self, channel: usize, option: u32, _select: u32) -> Option<(usize, usize)> {
        // RM0351 TIM15_OR1.ENCODER_MODE. TI1_RMP keeps its LSE selection.
        if self != Self::Fifteen || channel > 1 || channel == 0 && option & 1 != 0 {
            return None;
        }
        let timer = match option >> 1 & 3 {
            0 => return None,
            1 => Self::Two,
            2 => Self::Three,
            _ => Self::Four,
        };
        Some((timer.index(), channel))
    }
    fn route_mask(self, off: u32) -> u32 {
        match (self, off) {
            (Self::One | Self::Eight, 0x60) => 0x1cf07,
            (Self::One | Self::Eight, 0x64)
            | (Self::Fifteen | Self::Sixteen | Self::Seventeen, 0x60) => 0xf07,
            (Self::Two | Self::Three, 0x60) => 0x1c000,
            _ => 0,
        }
    }
    fn usb_sof(self, ts: u32, options: u32) -> bool {
        self == Self::Two && ts == 1 && options & 1 != 0
    }
    fn itr(self, ts: usize) -> Option<(usize, bool)> {
        let row = match self {
            Self::One => [
                Some((Self::Fifteen as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Four as usize, false)),
            ],
            Self::Eight => [
                Some((Self::One as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Four as usize, false)),
                Some((Self::Five as usize, false)),
            ],
            Self::Two => [
                Some((Self::One as usize, false)),
                Some((Self::Eight as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Four as usize, false)),
            ],
            Self::Three => [
                Some((Self::One as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Fifteen as usize, false)),
                Some((Self::Four as usize, false)),
            ],
            Self::Four => [
                Some((Self::One as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Eight as usize, false)),
            ],
            Self::Five => [
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Four as usize, false)),
                Some((Self::Eight as usize, false)),
            ],
            Self::Fifteen => [
                Some((Self::One as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Sixteen as usize, true)),
                Some((Self::Seventeen as usize, true)),
            ],
            _ => return None,
        };
        row[ts]
    }
    fn dma_supported(self) -> bool {
        true
    }
    fn capabilities(self) -> TimCapabilities {
        const GENERAL: TimCapabilities = TimCapabilities {
            counter_bits: 16,
            channels: 4,
            advanced: false,
            cr1: 0xbff,
            cr2: 0xf8,
            smcr: 0x1ffff,
            dier: 0x5f5f,
            sr: 0x1e5f,
            egr: 0x5f,
            ccmr1: 0x101ffff,
            ccmr2: 0x101ffff,
            ccer: 0xbbbb,
            psc: 0xffff,
            rcr: 0,
            bdtr: 0,
            dcr: 0x1f1f,
            dmar: 0xffff,
            or: 0,
        };
        const SINGLE: TimCapabilities = TimCapabilities {
            advanced: true,
            channels: 1,
            cr1: 0xb8f,
            cr2: 0x30d,
            smcr: 0,
            dier: 0x63e3,
            sr: 0x2e3,
            egr: 0xe3,
            ccmr1: 0x100ff,
            ccmr2: 0,
            ccer: 0xf,
            rcr: 0xff,
            bdtr: 0xfffff,
            or: 3,
            ..GENERAL
        };
        match self {
            Self::One | Self::Eight => TimCapabilities {
                advanced: true,
                cr2: 0xf5_7ffd,
                dier: 0x7fff,
                sr: 0x33fff,
                egr: 0x1ff,
                ccer: 0x33_3fff,
                // RM0351 TIM1/TIM8 REP extends beyond the SVD's low byte.
                rcr: 0xffff,
                bdtr: 0x3ffffff,
                or: 0x1f,
                ..GENERAL
            },
            // The pinned TIM15 SVD omits CH2, bonded on PA3 and PB15.
            Self::Fifteen => TimCapabilities {
                smcr: 0x100f7,
                channels: 2,
                cr2: 0x70d,
                dier: 0x67e7,
                sr: 0x6e7,
                egr: 0xe7,
                ccmr1: 0x101ffff,
                ccer: 0xbf,
                or: 7,
                ..SINGLE
            },
            Self::Sixteen => TimCapabilities { or: 7, ..SINGLE },
            Self::Seventeen => SINGLE,
            Self::Two | Self::Five => TimCapabilities {
                counter_bits: 32,
                or: if self == Self::Two { 0x0f } else { 0 },
                ..GENERAL
            },
            Self::Three => TimCapabilities { or: 3, ..GENERAL },
            Self::Four => GENERAL,
            Self::Six | Self::Seven => TimCapabilities {
                channels: 0,
                cr1: 0x88f,
                cr2: 0x70,
                smcr: 0,
                dier: 0x101,
                sr: 1,
                egr: 1,
                ccmr1: 0,
                ccmr2: 0,
                ccer: 0,
                dcr: 0,
                dmar: 0,
                ..GENERAL
            },
        }
    }
}
