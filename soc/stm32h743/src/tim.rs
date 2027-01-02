//! RM0433 timer groups. TIM1/8 expose four external channels to the shared IP.
use crate::gpio::PortId;
pub use mimop_stm32_common::ip::tim::{TimCapabilities, TimInstance, reg, signal};
pub type Tim = mimop_stm32_common::ip::tim::Tim<TimId>;
pub const IRQS: [usize; 17] = [
    24, 25, 26, 27, 28, 29, 30, 43, 44, 45, 46, 50, 54, 55, 116, 117, 118,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TimId {
    Tim2,
    Tim3,
    Tim4,
    Tim5,
    Tim6,
    Tim7,
    Tim12,
    Tim13,
    Tim14,
    Tim1,
    Tim8,
    Tim15,
    Tim16,
    Tim17,
}
impl TimId {
    pub const ALL: [Self; 14] = [
        Self::Tim2,
        Self::Tim3,
        Self::Tim4,
        Self::Tim5,
        Self::Tim6,
        Self::Tim7,
        Self::Tim12,
        Self::Tim13,
        Self::Tim14,
        Self::Tim1,
        Self::Tim8,
        Self::Tim15,
        Self::Tim16,
        Self::Tim17,
    ];
    // Index into IRQS. TIM12..14 share the first three TIM8 vectors.
    pub(crate) const fn irq_mask(self) -> u32 {
        match self {
            Self::Tim1 => 0xf,
            Self::Tim8 => 0xf << 7,
            Self::Tim2 | Self::Tim3 | Self::Tim4 => 1 << (4 + self as usize),
            Self::Tim5 | Self::Tim6 | Self::Tim7 => 1 << (11 + self as usize - Self::Tim5 as usize),
            Self::Tim12 | Self::Tim13 | Self::Tim14 => {
                1 << (7 + self as usize - Self::Tim12 as usize)
            }
            Self::Tim15 | Self::Tim16 | Self::Tim17 => {
                1 << (14 + self as usize - Self::Tim15 as usize)
            }
        }
    }
    pub const fn apb2(self) -> bool {
        self as usize >= Self::Tim1 as usize
    }
    // APB register slots and RCC enable/reset bits have the same numbering.
    pub const fn slot(self) -> u32 {
        match self {
            Self::Tim1 => 0,
            Self::Tim8 => 1,
            Self::Tim15 => 16,
            Self::Tim16 => 17,
            Self::Tim17 => 18,
            _ => self as u32,
        }
    }
    pub const fn base(self) -> u32 {
        (if self.apb2() {
            0x4001_0000
        } else {
            0x4000_0000
        }) + 1024 * self.slot()
    }
}

impl TimInstance for TimId {
    const EXTENDED_OUTPUTS: bool = true;
    fn signals(self, input: usize, _option: u32, select: u32) -> u32 {
        use signal::*;
        // RM0433 §§38.4.26–31, 39.4.22–29, 40.4.15, 41.5.20 and 41.6.18–20.
        match (self, input, select) {
            (_, 0..=4, 0) => PAD,
            (Self::Tim1 | Self::Tim8 | Self::Tim2, 4, 1 | 2) => select,
            (Self::Tim1, 4, 3..=5) => watchdog(1, select - 2),
            (Self::Tim8, 4, 3..=5) => watchdog(2, select - 2),
            (Self::Tim1 | Self::Tim8, 4, 6..=8) => watchdog(3, select - 5),
            (Self::Tim2, 4, 3) => LSE,
            (Self::Tim2, 4, 4) => SAI1_FS_A,
            (Self::Tim2, 4, 5) => SAI1_FS_B,
            (Self::Tim3, 4, 1) => COMP1,
            (Self::Tim5, 4, 1) => SAI2_FS_A,
            (Self::Tim5, 4, 2) => SAI2_FS_B,
            (Self::Tim1, 0, 1) => COMP1,
            (Self::Tim8, 0, 1) => COMP2,
            (Self::Tim2, 3, 1..=3) | (Self::Tim3, 0, 1..=3) => select,
            (Self::Tim12, 0, 1) => SPDIF_FRAME,
            (Self::Tim15, 0, 4) | (Self::Tim16, 0, 2) => LSE,
            (Self::Tim15, 0, 5) => CSI,
            (Self::Tim15, 0, 6) => MCO2,
            (Self::Tim16, 0, 1) => LSI,
            (Self::Tim16, 0, 3) => RTC_WAKEUP,
            (Self::Tim17, 0, 2) => HSE_DIV,
            (Self::Tim17, 0, 3) => MCO1,
            _ => 0,
        }
    }
    fn linked_input(self, channel: usize, _option: u32, select: u32) -> Option<(usize, usize)> {
        let timer = match (self, channel, select) {
            (Self::Tim15, 0 | 1, 1) => Self::Tim2,
            (Self::Tim15, 0 | 1, 2) => Self::Tim3,
            (Self::Tim15, 0 | 1, 3) => Self::Tim4,
            _ => return None,
        };
        Some((timer as usize, channel))
    }
    fn route_mask(self, off: u32) -> u32 {
        match (self, off) {
            (Self::Tim1 | Self::Tim8, 0x60) => 0x3cf07,
            (Self::Tim1 | Self::Tim8, 0x64) | (Self::Tim15 | Self::Tim16 | Self::Tim17, 0x60) => {
                0xf07
            }
            (Self::Tim2 | Self::Tim3 | Self::Tim4 | Self::Tim5, 0x60) => 0x3c000,
            (Self::Tim6 | Self::Tim7, _) => 0,
            (_, 0x68) => 0x0f0f0f0f,
            _ => 0,
        }
    }
    fn usb_sof(self, ts: u32, _options: u32) -> bool {
        matches!((self, ts), (Self::Tim2, 10) | (Self::Tim5, 12))
    }
    fn can_cycle(self, ts: u32) -> bool {
        (self, ts) == (Self::Tim5, 10)
    }
    fn internal_input(self, channel: usize, select: u32) -> bool {
        // RM0433 TIM5_TISEL: fdcan1_tmp and fdcan1_rtp.
        self == Self::Tim5 && channel == 0 && select <= 2
    }
    fn itr(self, ts: usize) -> Option<(usize, bool)> {
        let row = match self {
            Self::Tim1 => [
                Some((Self::Tim15 as usize, false)),
                Some((Self::Tim2 as usize, false)),
                Some((Self::Tim3 as usize, false)),
                Some((Self::Tim4 as usize, false)),
            ],
            Self::Tim8 => [
                Some((Self::Tim1 as usize, false)),
                Some((Self::Tim2 as usize, false)),
                Some((Self::Tim4 as usize, false)),
                Some((Self::Tim5 as usize, false)),
            ],
            Self::Tim2 => [
                Some((Self::Tim1 as usize, false)),
                Some((Self::Tim8 as usize, false)),
                Some((Self::Tim3 as usize, false)),
                Some((Self::Tim4 as usize, false)),
            ],
            Self::Tim3 => [
                Some((Self::Tim1 as usize, false)),
                Some((Self::Tim2 as usize, false)),
                Some((Self::Tim15 as usize, false)),
                Some((Self::Tim4 as usize, false)),
            ],
            Self::Tim4 => [
                Some((Self::Tim1 as usize, false)),
                Some((Self::Tim2 as usize, false)),
                Some((Self::Tim3 as usize, false)),
                Some((Self::Tim8 as usize, false)),
            ],
            Self::Tim5 => [
                Some((Self::Tim1 as usize, false)),
                Some((Self::Tim8 as usize, false)),
                Some((Self::Tim3 as usize, false)),
                Some((Self::Tim4 as usize, false)),
            ],
            Self::Tim15 => [
                Some((Self::Tim1 as usize, false)),
                Some((Self::Tim3 as usize, false)),
                Some((Self::Tim16 as usize, true)),
                Some((Self::Tim17 as usize, true)),
            ],
            Self::Tim12 => [
                Some((Self::Tim4 as usize, false)),
                Some((Self::Tim5 as usize, false)),
                Some((Self::Tim13 as usize, true)),
                Some((Self::Tim14 as usize, true)),
            ],
            _ => return None,
        };
        row[ts]
    }
    fn dormant_trigger(self, ts: u32) -> bool {
        // RM0433 table 341. Without PTP the MAC gives no PPS, and OTG1 has no cable.
        matches!(
            (self, ts),
            (Self::Tim2, 8..=9) | (Self::Tim3, 8) | (Self::Tim5, 11)
        )
    }
    fn dma_supported(self) -> bool {
        !matches!(self, Self::Tim12 | Self::Tim13 | Self::Tim14)
    }
    fn capabilities(self) -> TimCapabilities {
        const GENERAL: TimCapabilities = TimCapabilities {
            counter_bits: 16,
            channels: 4,
            advanced: false,
            cr1: 0xbff,
            cr2: 0xf8,
            smcr: 0x31fff7,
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
        match self {
            Self::Tim1 | Self::Tim8 => TimCapabilities {
                advanced: true,
                smcr: 0x1fff7,
                cr2: 0xf5_7ffd,
                dier: 0x7fff,
                sr: 0x33fff,
                egr: 0x1ff,
                ccer: 0x33_bfff,
                rcr: 0xffff,
                bdtr: 0x3ffffff,
                ..GENERAL
            },
            Self::Tim2 | Self::Tim5 => TimCapabilities {
                counter_bits: 32,
                ..GENERAL
            },
            Self::Tim3 | Self::Tim4 => GENERAL,
            Self::Tim6 | Self::Tim7 => BASIC,
            Self::Tim12 => TimCapabilities {
                channels: 2,
                cr1: 0xb8f,
                smcr: 0x100f7,
                dier: 0x47,
                sr: 0x647,
                egr: 0x47,
                ccmr1: 0x101ffff,
                ccer: 0xbb,
                ..BASIC
            },
            Self::Tim13 | Self::Tim14 => TimCapabilities {
                channels: 1,
                cr1: 0xb87,
                cr2: 0,
                dier: 3,
                sr: 0x203,
                egr: 3,
                ccmr1: 0x100ff,
                ccer: 0xb,
                ..BASIC
            },
            Self::Tim15 => TimCapabilities {
                advanced: true,
                channels: 2,
                cr1: 0xb8f,
                cr2: 0x7fd,
                smcr: 0x100f7,
                dier: 0x67e7,
                sr: 0x6e7,
                egr: 0xe7,
                ccmr2: 0,
                ccer: 0xbf,
                rcr: 255,
                bdtr: 0xfffff,
                ..GENERAL
            },
            Self::Tim16 | Self::Tim17 => TimCapabilities {
                advanced: true,
                channels: 1,
                cr1: 0xb8f,
                cr2: 0x30d,
                smcr: 0,
                dier: 0x23a3,
                sr: 0x2a3,
                egr: 0xa3,
                ccmr1: 0x100ff,
                ccmr2: 0,
                ccer: 0xf,
                rcr: 255,
                bdtr: 0xfffff,
                ..GENERAL
            },
        }
    }
}

// STM32H743ZITx.xml and GPIO-STM32H747_gpio_v1_0_Modes.xml, zero-based channels.
pub(crate) const PINS: &[(PortId, usize, u32, TimId, usize)] = &[
    (PortId::A, 7, 1, TimId::Tim1, 4),
    (PortId::B, 0, 1, TimId::Tim1, 5),
    (PortId::B, 1, 1, TimId::Tim1, 6),
    (PortId::B, 13, 1, TimId::Tim1, 4),
    (PortId::B, 14, 1, TimId::Tim1, 5),
    (PortId::B, 15, 1, TimId::Tim1, 6),
    (PortId::E, 10, 1, TimId::Tim1, 5),
    (PortId::E, 12, 1, TimId::Tim1, 6),
    (PortId::E, 8, 1, TimId::Tim1, 4),
    (PortId::A, 1, 4, TimId::Tim15, 4),
    (PortId::E, 4, 4, TimId::Tim15, 4),
    (PortId::B, 6, 1, TimId::Tim16, 4),
    (PortId::F, 8, 1, TimId::Tim16, 4),
    (PortId::B, 7, 1, TimId::Tim17, 4),
    (PortId::F, 9, 1, TimId::Tim17, 4),
    (PortId::A, 5, 3, TimId::Tim8, 4),
    (PortId::A, 7, 3, TimId::Tim8, 4),
    (PortId::B, 0, 3, TimId::Tim8, 5),
    (PortId::B, 1, 3, TimId::Tim8, 6),
    (PortId::B, 14, 3, TimId::Tim8, 5),
    (PortId::B, 15, 3, TimId::Tim8, 6),
    (PortId::A, 0, 1, TimId::Tim2, 0),
    (PortId::A, 0, 2, TimId::Tim5, 0),
    (PortId::A, 1, 1, TimId::Tim2, 1),
    (PortId::A, 1, 2, TimId::Tim5, 1),
    (PortId::A, 10, 1, TimId::Tim1, 2),
    (PortId::A, 11, 1, TimId::Tim1, 3),
    (PortId::A, 15, 1, TimId::Tim2, 0),
    (PortId::A, 2, 4, TimId::Tim15, 0),
    (PortId::A, 2, 1, TimId::Tim2, 2),
    (PortId::A, 2, 2, TimId::Tim5, 2),
    (PortId::A, 3, 4, TimId::Tim15, 1),
    (PortId::A, 3, 1, TimId::Tim2, 3),
    (PortId::A, 3, 2, TimId::Tim5, 3),
    (PortId::A, 5, 1, TimId::Tim2, 0),
    (PortId::A, 6, 9, TimId::Tim13, 0),
    (PortId::A, 6, 2, TimId::Tim3, 0),
    (PortId::A, 7, 9, TimId::Tim14, 0),
    (PortId::A, 7, 2, TimId::Tim3, 1),
    (PortId::A, 8, 1, TimId::Tim1, 0),
    (PortId::A, 9, 1, TimId::Tim1, 1),
    (PortId::B, 0, 2, TimId::Tim3, 2),
    (PortId::B, 1, 2, TimId::Tim3, 3),
    (PortId::B, 10, 1, TimId::Tim2, 2),
    (PortId::B, 11, 1, TimId::Tim2, 3),
    (PortId::B, 14, 2, TimId::Tim12, 0),
    (PortId::B, 15, 2, TimId::Tim12, 1),
    (PortId::B, 3, 1, TimId::Tim2, 1),
    (PortId::B, 4, 2, TimId::Tim3, 0),
    (PortId::B, 5, 2, TimId::Tim3, 1),
    (PortId::B, 6, 2, TimId::Tim4, 0),
    (PortId::B, 7, 2, TimId::Tim4, 1),
    (PortId::B, 8, 1, TimId::Tim16, 0),
    (PortId::B, 8, 2, TimId::Tim4, 2),
    (PortId::B, 9, 1, TimId::Tim17, 0),
    (PortId::B, 9, 2, TimId::Tim4, 3),
    (PortId::C, 6, 2, TimId::Tim3, 0),
    (PortId::C, 6, 3, TimId::Tim8, 0),
    (PortId::C, 7, 2, TimId::Tim3, 1),
    (PortId::C, 7, 3, TimId::Tim8, 1),
    (PortId::C, 8, 2, TimId::Tim3, 2),
    (PortId::C, 8, 3, TimId::Tim8, 2),
    (PortId::C, 9, 2, TimId::Tim3, 3),
    (PortId::C, 9, 3, TimId::Tim8, 3),
    (PortId::D, 12, 2, TimId::Tim4, 0),
    (PortId::D, 13, 2, TimId::Tim4, 1),
    (PortId::D, 14, 2, TimId::Tim4, 2),
    (PortId::D, 15, 2, TimId::Tim4, 3),
    (PortId::E, 11, 1, TimId::Tim1, 1),
    (PortId::E, 13, 1, TimId::Tim1, 2),
    (PortId::E, 14, 1, TimId::Tim1, 3),
    (PortId::E, 5, 4, TimId::Tim15, 0),
    (PortId::E, 6, 4, TimId::Tim15, 1),
    (PortId::E, 9, 1, TimId::Tim1, 0),
    (PortId::F, 6, 1, TimId::Tim16, 0),
    (PortId::F, 7, 1, TimId::Tim17, 0),
    (PortId::F, 8, 9, TimId::Tim13, 0),
    (PortId::F, 9, 9, TimId::Tim14, 0),
];

// Match each bonded timer channel in the ST alternate function table.
#[test]
fn timer_channels_match_st_pin_data() {
    for &(pad, af, signals) in crate::pin_functions::SIGNALS {
        for &name in signals {
            if !name.starts_with("TIM") || !name.contains("_CH") {
                continue;
            }
            let &(_, _, _, id, ch) = PINS
                .iter()
                .find(|&&(port, pin, function, _, _)| {
                    port as u8 == pad / 16
                        && pin == usize::from(pad % 16)
                        && function == u32::from(af)
                })
                .unwrap_or_else(|| panic!("{name} on {pad} AF{af}"));
            let suffix = if ch >= 4 { "N" } else { "" };
            assert_eq!(
                name,
                format!(
                    "TIM{}_CH{}{suffix}",
                    format!("{id:?}").trim_start_matches("Tim"),
                    ch % 4 + 1
                )
            );
        }
    }
}
