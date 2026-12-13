//! RM0351 general-purpose and basic timers on APB1.
pub use essiun_st_ip::tim::{TimCapabilities, TimInstance, reg};
pub type Tim = essiun_st_ip::tim::Tim<TimId>;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TimId {
    Two,
    Three,
    Four,
    Five,
    Six,
    Seven,
}
impl TimId {
    pub const ALL: [Self; 6] = [
        Self::Two,
        Self::Three,
        Self::Four,
        Self::Five,
        Self::Six,
        Self::Seven,
    ];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        crate::memory_map::TIM2_BASE + self as u32 * 1024
    }
    pub const fn irq(self) -> usize {
        [28, 29, 30, 50, 54, 55][self.index()]
    }
}
impl TimInstance for TimId {
    fn dma_supported(self) -> bool {
        true
    }
    fn capabilities(self) -> TimCapabilities {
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
            ccmr1: 0x101ffff,
            ccmr2: 0x101ffff,
            ccer: 0xbbbb,
            psc: 0xffff,
            rcr: 0,
            bdtr: 0,
            dcr: 0x1f1f,
            dmar: 0xffff,
            or: 0,
            ti_remap: None,
        };
        match self {
            Self::Two | Self::Five => TimCapabilities {
                counter_bits: 32,
                or: if self == Self::Two { 0x1f } else { 0x3 },
                ..GENERAL
            },
            Self::Three | Self::Four => GENERAL,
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
        }
    }
}
