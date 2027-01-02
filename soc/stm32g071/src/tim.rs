//! STM32G071 timer instances (RM0444 TIM chapters; SVD register masks).
use crate::{memory_map as m, rcc};
pub use mimop_stm32_common::ip::tim::{TimCapabilities, TimInstance, reg, signal};
pub type Tim = mimop_stm32_common::ip::tim::Tim<TimId>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TimId {
    One,
    Two,
    Three,
    Six,
    Seven,
    Fourteen,
    Fifteen,
    Sixteen,
    Seventeen,
}
impl TimId {
    pub const ALL: [Self; 9] = [
        Self::One,
        Self::Two,
        Self::Three,
        Self::Six,
        Self::Seven,
        Self::Fourteen,
        Self::Fifteen,
        Self::Sixteen,
        Self::Seventeen,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::One => "TIM1",
            Self::Two => "TIM2",
            Self::Three => "TIM3",
            Self::Six => "TIM6",
            Self::Seven => "TIM7",
            Self::Fourteen => "TIM14",
            Self::Fifteen => "TIM15",
            Self::Sixteen => "TIM16",
            Self::Seventeen => "TIM17",
        }
    }
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
            Self::Three => 2,
            Self::Six => 3,
            Self::Seven => 4,
            Self::Fourteen => 5,
            Self::Fifteen => 6,
            Self::Sixteen => 7,
            Self::Seventeen => 8,
        }
    }
    pub const fn base(self) -> u32 {
        match self {
            Self::One => m::TIM1_BASE,
            Self::Two => m::TIM2_BASE,
            Self::Three => m::TIM3_BASE,
            Self::Six => m::TIM6_BASE,
            Self::Seven => m::TIM7_BASE,
            Self::Fourteen => m::TIM14_BASE,
            Self::Fifteen => m::TIM15_BASE,
            Self::Sixteen => m::TIM16_BASE,
            Self::Seventeen => m::TIM17_BASE,
        }
    }
    pub const fn gate(self) -> (u32, u8) {
        match self {
            Self::One => (rcc::reg::APBENR2, 11),
            Self::Two => (rcc::reg::APBENR1, 0),
            Self::Three => (rcc::reg::APBENR1, 1),
            Self::Six => (rcc::reg::APBENR1, 4),
            Self::Seven => (rcc::reg::APBENR1, 5),
            Self::Fourteen => (rcc::reg::APBENR2, 15),
            Self::Fifteen => (rcc::reg::APBENR2, 16),
            Self::Sixteen => (rcc::reg::APBENR2, 17),
            Self::Seventeen => (rcc::reg::APBENR2, 18),
        }
    }
    pub const fn capabilities(self) -> TimCapabilities {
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
        const BASIC: TimCapabilities = TimCapabilities {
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
        };
        const SINGLE: TimCapabilities = TimCapabilities {
            channels: 1,
            cr1: 0xb8f,
            cr2: 0,
            smcr: 0,
            dier: 3,
            sr: 0x203,
            egr: 3,
            ccmr1: 0x100ff,
            ccmr2: 0,
            ccer: 0xb,
            dcr: 0,
            dmar: 0,
            ..GENERAL
        };
        match self {
            Self::One => TimCapabilities {
                advanced: true,
                cr2: 0xf5_7ffd,
                dier: 0x7fff,
                sr: 0x33fff,
                egr: 0x1ff,
                ccer: 0x33_bfff,
                rcr: 0xffff,
                bdtr: 0x3fffffff,
                or: 1,
                ..GENERAL
            },
            Self::Two => TimCapabilities {
                counter_bits: 32,
                or: 1,
                ..GENERAL
            },
            Self::Three => TimCapabilities { or: 1, ..GENERAL },
            Self::Six | Self::Seven => BASIC,
            Self::Fourteen => SINGLE,
            Self::Fifteen => TimCapabilities {
                channels: 2,
                advanced: true,
                cr1: 0xb8f,
                cr2: 0x7fd,
                smcr: 0x100f7,
                dier: 0x67e7,
                sr: 0x6e7,
                egr: 0xe7,
                ccmr1: 0x1017f7f,
                ccmr2: 0,
                ccer: 0xbf,
                rcr: 0xff,
                bdtr: 0x140fffff,
                ..GENERAL
            },
            Self::Sixteen | Self::Seventeen => TimCapabilities {
                advanced: true,
                cr1: 0xb8f,
                cr2: 0x30d,
                dier: 0x23a3,
                sr: 0x2a3,
                egr: 0xa3,
                ccmr1: 0x1007f,
                ccer: 0xf,
                rcr: 0xff,
                bdtr: 0x140fffff,
                dcr: 0x1f1f,
                dmar: 0xffff,
                ..SINGLE
            },
        }
    }
    pub const fn extra_mask(self, off: u32) -> u32 {
        match (self, off) {
            (Self::One | Self::Two | Self::Three, 0x50) => 1,
            (Self::One, 0x54) => 0x0101_fcfc,
            (Self::One, 0x58) => 0xe000_ffff,
            (Self::One, 0x5c) => 0xffff,
            (Self::One, 0x60) => 0x1ce07,
            (Self::One, 0x64) => 0xf07,
            (Self::Two | Self::Three, 0x60) => 0x3c000,
            (Self::One | Self::Two | Self::Three, 0x68) => 0xf0f,
            (Self::Fourteen, 0x68) => 0xf,
            (Self::Fifteen, 0x60) => 0x1e0f,
            (Self::Sixteen | Self::Seventeen, 0x60) => 0xf07,
            (Self::Fifteen | Self::Sixteen | Self::Seventeen, 0x68) => 0xf0f,
            _ => 0,
        }
    }
}
impl TimInstance for TimId {
    const EXTENDED_OUTPUTS: bool = true;
    fn signals(self, input: usize, option: u32, select: u32) -> u32 {
        use signal::*;
        // RM0444 §§21.4, 22.4, 24.4.12, 25.5.20, 25.6.18 and 25.6.20.
        match (self, input, select) {
            (Self::One | Self::Two | Self::Three, 5, _) => 1 << option,
            (_, 0..=4, 0) => PAD,
            (Self::One | Self::Two | Self::Three, 0, 1) => COMP1,
            (Self::One | Self::Two | Self::Three, 1, 1) => COMP2,
            (Self::Fourteen, 0, 1) => RTC_CLK,
            (Self::Fourteen, 0, 2) | (Self::Seventeen, 0, 2) => HSE_DIV,
            (Self::Fourteen, 0, 3) | (Self::Seventeen, 0, 3) => MCO1,
            (Self::Sixteen, 0, 1) => LSI,
            (Self::Sixteen, 0, 2) => LSE,
            (Self::Sixteen, 0, 3) => RTC_WAKEUP,
            (Self::One | Self::Two | Self::Three, 4, 1) => COMP1,
            (Self::One | Self::Two | Self::Three, 4, 2) => COMP2,
            (Self::One, 4, 3..=5) => watchdog(1, select - 2),
            (Self::Two, 4, 3) => LSE,
            _ => 0,
        }
    }
    fn linked_input(self, channel: usize, _option: u32, select: u32) -> Option<(usize, usize)> {
        // RM0444 §25.5.20. TIM15 measures the encoder inputs of TIM2 or TIM3.
        match (self, channel, select) {
            (Self::Fifteen, 0..=1, 1) => Some((Self::Two as usize, channel)),
            (Self::Fifteen, 0..=1, 2) => Some((Self::Three as usize, channel)),
            _ => None,
        }
    }
    fn route_mask(self, off: u32) -> u32 {
        self.extra_mask(off)
    }
    fn itr(self, ts: usize) -> Option<(usize, bool)> {
        let row = match self {
            Self::One => [
                Some((Self::Fifteen as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Seventeen as usize, true)),
            ],
            Self::Two => [
                Some((Self::One as usize, false)),
                Some((Self::Fifteen as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Fourteen as usize, true)),
            ],
            Self::Three => [
                Some((Self::One as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Fifteen as usize, false)),
                Some((Self::Fourteen as usize, true)),
            ],
            Self::Fifteen => [
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Sixteen as usize, true)),
                Some((Self::Seventeen as usize, true)),
            ],
            _ => return None,
        };
        row[ts]
    }
    fn dma_supported(self) -> bool {
        !matches!(self, Self::Fourteen)
    }
    fn capabilities(self) -> TimCapabilities {
        self.capabilities()
    }
}
