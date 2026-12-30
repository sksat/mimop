//! DS10198 LQFP64 bonding and RM0351 Rev 9 §8 GPIO reset modes.
pub use mimop_stm32_common::ip::gpio::*;
pub type GpioPort = mimop_stm32_common::ip::gpio::GpioPort<PortId>;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PortId {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
}
impl PortId {
    pub const ALL: [Self; 8] = [
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::E,
        Self::F,
        Self::G,
        Self::H,
    ];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn base(self) -> u32 {
        crate::memory_map::GPIOA_BASE + self as u32 * 1024
    }
    pub const fn letter(self) -> char {
        (b'A' + self as u8) as char
    }
}
impl GpioPortInstance for PortId {
    fn capabilities(self) -> GpioPortCapabilities {
        // The pinned SVD uses input mode on ordinary pads. L4 resets those pads to analog.
        let (moder, ospeedr, pupdr, pads) = match self {
            Self::A => (0xabff_ffff, 0x0c00_0000, 0x6400_0000, 65535),
            Self::B => (0xffff_febf, 0, 0x100, 65535),
            Self::C => (!0, 0, 0, 65535),
            Self::D => (!0, 0, 0, 4),
            Self::H => (!0, 0, 0, 3),
            _ => (!0, 0, 0, 0),
        };
        GpioPortCapabilities {
            moder,
            ospeedr,
            pupdr,
            pads,
            brr: true,
        }
    }
}

pub type Pad = (PortId, usize);
pub fn pad_key((port, pin): Pad) -> u16 {
    assert!(pin < 16);
    (port.index() * 16 + pin) as u16
}
