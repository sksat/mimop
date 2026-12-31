//! Timer IP engine lives in `mimop_stm32_common::ip::tim`; this module holds F103 instance data.
use crate::memory_map as map;
pub use mimop_stm32_common::ip::tim::*;

pub type Tim = mimop_stm32_common::ip::tim::Tim<TimId>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// STM32 timer instance.
pub enum TimId {
    One,
    Two,
    Three,
    Four,
}
impl TimId {
    pub const ALL: [Self; 4] = [Self::One, Self::Two, Self::Three, Self::Four];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        [
            map::TIM1_BASE,
            map::TIM2_BASE,
            map::TIM3_BASE,
            map::TIM4_BASE,
        ][self.index()]
    }
    pub const fn peripheral_id(self) -> crate::rcc::PeripheralId {
        use crate::rcc::PeripheralId::*;
        [Tim1, Tim2, Tim3, Tim4][self.index()]
    }
    pub const fn apb2(self) -> bool {
        matches!(self, Self::One)
    }
    /// Hardware capabilities of this F103 instance.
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
            ccer: 0x3333,
            psc: 0xffff,
            rcr: 0,
            bdtr: 0,
            dcr: 0x1f1f,
            dmar: 0xffff,
            or: 0,
            ti_remap: None,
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
            Self::Two | Self::Three | Self::Four => GENERAL,
        }
    }
}

impl TimInstance for TimId {
    fn itr(self, ts: usize) -> Option<(usize, bool)> {
        let row = match self {
            Self::One => [
                None,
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
                None,
                Some((Self::Four as usize, false)),
            ],
            Self::Four => [
                Some((Self::One as usize, false)),
                Some((Self::Two as usize, false)),
                Some((Self::Three as usize, false)),
                None,
            ],
        };
        row[ts]
    }
    fn reversed_encoder_modes(self) -> bool {
        true
    }
    fn dma_supported(self) -> bool {
        true
    }
    fn capabilities(self) -> TimCapabilities {
        TimId::capabilities(self)
    }
}
