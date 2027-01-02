//! Timer IP engine lives in `mimop_stm32_common::ip::tim`; this module holds F4 instance data.
use crate::memory_map as map;
pub use mimop_stm32_common::ip::tim::*;

pub type Tim = mimop_stm32_common::ip::tim::Tim<TimId>;

// F4 instance data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// STM32 timer instance.
pub enum TimId {
    /// TIM1.
    One,
    /// TIM2.
    Two,
    /// TIM3.
    Three,
    /// TIM4.
    Four,
    /// TIM5.
    Five,
    /// TIM9.
    Nine,
    /// TIM10.
    Ten,
    /// TIM11.
    Eleven,
    /// TIM6.
    Six,
    /// TIM7.
    Seven,
    /// TIM8.
    Eight,
    /// TIM12.
    Twelve,
    /// TIM13.
    Thirteen,
    /// TIM14.
    Fourteen,
    /// TIM2 with TIM8 on ITR1.
    Two446,
    /// TIM4 with TIM8 on ITR3.
    Four446,
    /// TIM5 with TIM8 on ITR3.
    Five446,
    /// TIM11 with SPDIFRX on TI1.
    Eleven446,
}
impl TimId {
    /// All supported timer instances.
    pub const ALL: [Self; 8] = [
        Self::One,
        Self::Two,
        Self::Three,
        Self::Four,
        Self::Five,
        Self::Nine,
        Self::Ten,
        Self::Eleven,
    ];
    pub(crate) const BANK: [Self; 14] = [
        Self::One,
        Self::Two,
        Self::Three,
        Self::Four,
        Self::Five,
        Self::Nine,
        Self::Ten,
        Self::Eleven,
        Self::Six,
        Self::Seven,
        Self::Eight,
        Self::Twelve,
        Self::Thirteen,
        Self::Fourteen,
    ];
    /// Index in the SoC timer array.
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two | Self::Two446 => 1,
            Self::Three => 2,
            Self::Four | Self::Four446 => 3,
            Self::Five | Self::Five446 => 4,
            Self::Nine => 5,
            Self::Ten => 6,
            Self::Eleven | Self::Eleven446 => 7,
            Self::Six => 8,
            Self::Seven => 9,
            Self::Eight => 10,
            Self::Twelve => 11,
            Self::Thirteen => 12,
            Self::Fourteen => 13,
        }
    }
    /// Peripheral MMIO base address.
    pub const fn base(self) -> u32 {
        match self {
            Self::One => map::TIM1_BASE,
            Self::Two | Self::Two446 => map::TIM2_BASE,
            Self::Three => map::TIM3_BASE,
            Self::Four | Self::Four446 => map::TIM4_BASE,
            Self::Five | Self::Five446 => map::TIM5_BASE,
            Self::Nine => map::TIM9_BASE,
            Self::Ten => map::TIM10_BASE,
            Self::Eleven | Self::Eleven446 => map::TIM11_BASE,
            Self::Six => map::TIM6_BASE,
            Self::Seven => map::TIM7_BASE,
            Self::Eight => map::TIM8_BASE,
            Self::Twelve => map::TIM12_BASE,
            Self::Thirteen => map::TIM13_BASE,
            Self::Fourteen => map::TIM14_BASE,
        }
    }
    /// Whether the timer uses APB2.
    pub const fn apb2(self) -> bool {
        matches!(
            self,
            Self::One | Self::Eight | Self::Nine | Self::Ten | Self::Eleven | Self::Eleven446
        )
    }
    /// Hardware capabilities of this timer instance.
    pub const fn capabilities(self) -> TimCapabilities {
        const GENERAL: TimCapabilities = TimCapabilities {
            counter_bits: 16,
            channels: 4,
            advanced: false,
            cr1: 0x3ff,
            cr2: 0xf8,
            smcr: 0xfff7,
            dier: 0x5f5f,
            sr: 0x1e5f,
            egr: 0x5f,
            ccmr1: 0xffff,
            ccmr2: 0xffff,
            ccer: 0xbbbb,
            psc: 0xffff,
            rcr: 0,
            bdtr: 0,
            dcr: 0x1f1f,
            dmar: 0xffff,
            or: 0,
        };
        const ONE_CHANNEL: TimCapabilities = TimCapabilities {
            channels: 1,
            cr1: 0x387,
            cr2: 0,
            smcr: 0,
            dier: 3,
            sr: 0x203,
            egr: 3,
            ccmr1: 0x7f,
            ccmr2: 0,
            ccer: 0xb,
            dcr: 0,
            dmar: 0,
            ..GENERAL
        };
        match self {
            Self::One | Self::Eight => TimCapabilities {
                advanced: true,
                cr2: 0x7ffd,
                dier: 0x7fff,
                sr: 0x1eff,
                egr: 0xff,
                ccer: 0x3fff,
                rcr: 0xff,
                bdtr: 0xffff,
                ..GENERAL
            },
            Self::Two | Self::Two446 => TimCapabilities {
                counter_bits: 32,
                or: 0xc00,
                ..GENERAL
            },
            Self::Three | Self::Four | Self::Four446 => GENERAL,
            Self::Six | Self::Seven => TimCapabilities {
                channels: 0,
                cr1: 0x8f,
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
            Self::Five | Self::Five446 => TimCapabilities {
                counter_bits: 32,
                or: 0xc0,
                ..GENERAL
            },
            Self::Nine | Self::Twelve => TimCapabilities {
                channels: 2,
                cr1: 0x38f,
                cr2: 0x70,
                smcr: 0xf7,
                dier: 0x47,
                sr: 0x647,
                egr: 0x47,
                ccmr1: 0x7f7f,
                ccmr2: 0,
                ccer: 0xbb,
                dcr: 0,
                dmar: 0,
                ..GENERAL
            },
            Self::Ten | Self::Thirteen | Self::Fourteen => ONE_CHANNEL,
            Self::Eleven | Self::Eleven446 => TimCapabilities {
                or: 3,
                ..ONE_CHANNEL
            },
        }
    }
}

impl TimInstance for TimId {
    fn signals(self, input: usize, option: u32, _select: u32) -> u32 {
        use signal::*;
        // RM0383 §§13.4.21 and 14.5.11, RM0390 §§17.4.20 and 18.5.11.
        match (self, input) {
            (Self::Five | Self::Five446, 3) => {
                [PAD, LSI, LSE, RTC_WAKEUP][option as usize >> 6 & 3]
            }
            (Self::Eleven | Self::Eleven446, 0) if option & 3 == 2 => HSE_DIV,
            (Self::Eleven446, 0) if option & 3 == 1 => SPDIF_FRAME,
            (_, 0..=4) => PAD,
            _ => 0,
        }
    }
    fn usb_sof(self, ts: u32, options: u32) -> bool {
        matches!(self, Self::Two | Self::Two446) && ts == 1 && options & 0xc00 == 0x800
    }
    fn unconnected_itr(self, ts: u32, options: u32) -> bool {
        ts == 1
            && matches!(
                (self, options & 0xc00),
                (Self::Two, 0x400 | 0xc00) | (Self::Two446, 0xc00)
            )
    }
    fn itr(self, ts: usize) -> Option<(usize, bool)> {
        // RM0390 tables 108, 112 and 115.
        if matches!(
            (self, ts),
            (Self::Two446, 1) | (Self::Four446 | Self::Five446, 3)
        ) {
            return Some((Self::Eight.index(), false));
        }
        let row = match self {
            Self::Eight => [
                Some((0, false)),
                Some((1, false)),
                Some((3, false)),
                Some((4, false)),
            ],
            Self::Twelve => [
                Some((3, false)),
                Some((4, false)),
                Some((12, true)),
                Some((13, true)),
            ],
            Self::One => [
                Some((Self::Five as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Four as usize, false)),
            ],
            Self::Two | Self::Two446 => [
                Some((Self::One as usize, false)),
                None,
                Some((Self::Three as usize, false)),
                Some((Self::Four as usize, false)),
            ],
            Self::Three => [
                Some((Self::One as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Five as usize, false)),
                Some((Self::Four as usize, false)),
            ],
            Self::Four | Self::Four446 => [
                Some((Self::One as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                None,
            ],
            Self::Five | Self::Five446 => [
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Four as usize, false)),
                None,
            ],
            Self::Nine => [
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Ten as usize, true)),
                Some((Self::Eleven as usize, true)),
            ],
            _ => return None,
        };
        row[ts]
    }
    fn dma_supported(self) -> bool {
        matches!(
            self,
            Self::One
                | Self::Two
                | Self::Three
                | Self::Four
                | Self::Five
                | Self::Two446
                | Self::Four446
                | Self::Five446
                | Self::Six
                | Self::Seven
                | Self::Eight
        )
    }
    fn capabilities(self) -> TimCapabilities {
        TimId::capabilities(self)
    }
}
