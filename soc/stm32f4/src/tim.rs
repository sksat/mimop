//! Timer IP engine lives in `mimop_stm32_common::ip::tim`; this module holds F411 instance data.
use crate::memory_map as map;
pub use mimop_stm32_common::ip::tim::*;

pub type Tim = mimop_stm32_common::ip::tim::Tim<TimId>;

// F411 instance data.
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
    /// Index in the SoC timer array.
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
            Self::Three => 2,
            Self::Four => 3,
            Self::Five => 4,
            Self::Nine => 5,
            Self::Ten => 6,
            Self::Eleven => 7,
        }
    }
    /// Peripheral MMIO base address.
    pub const fn base(self) -> u32 {
        match self {
            Self::One => map::TIM1_BASE,
            Self::Two => map::TIM2_BASE,
            Self::Three => map::TIM3_BASE,
            Self::Four => map::TIM4_BASE,
            Self::Five => map::TIM5_BASE,
            Self::Nine => map::TIM9_BASE,
            Self::Ten => map::TIM10_BASE,
            Self::Eleven => map::TIM11_BASE,
        }
    }
    /// Whether the timer uses APB2.
    pub const fn apb2(self) -> bool {
        matches!(self, Self::One | Self::Nine | Self::Ten | Self::Eleven)
    }
    /// Hardware capabilities of this F411 instance.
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
            ti_remap: None,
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
            Self::One => TimCapabilities {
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
            Self::Two => TimCapabilities {
                counter_bits: 32,
                or: 0xc00,
                ..GENERAL
            },
            Self::Three | Self::Four => GENERAL,
            Self::Five => TimCapabilities {
                counter_bits: 32,
                or: 0xc0,
                ti_remap: Some((0xc0, 3)),
                ..GENERAL
            },
            Self::Nine => TimCapabilities {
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
            Self::Ten => ONE_CHANNEL,
            Self::Eleven => TimCapabilities {
                or: 3,
                ti_remap: Some((3, 0)),
                ..ONE_CHANNEL
            },
        }
    }
}

impl TimInstance for TimId {
    fn itr(self, ts: usize) -> Option<(usize, bool)> {
        let row = match self {
            Self::One => [
                Some((Self::Five as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                Some((Self::Four as usize, false)),
            ],
            Self::Two => [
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
            Self::Four => [
                Some((Self::One as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                None,
            ],
            Self::Five => [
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
            Self::One | Self::Two | Self::Three | Self::Four | Self::Five
        )
    }
    fn capabilities(self) -> TimCapabilities {
        TimId::capabilities(self)
    }
}
