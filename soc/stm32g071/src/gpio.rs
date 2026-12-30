//! G071 GPIO instance data; register behavior is shared with F411.
pub use mimop_stm32_common::ip::gpio::*;
pub type GpioPort = mimop_stm32_common::ip::gpio::GpioPort<PortId>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PortId {
    A,
    B,
    C,
    D,
    F,
}
impl PortId {
    pub const ALL: [Self; 5] = [Self::A, Self::B, Self::C, Self::D, Self::F];
    pub const fn letter(self) -> char {
        match self {
            Self::A => 'A',
            Self::B => 'B',
            Self::C => 'C',
            Self::D => 'D',
            Self::F => 'F',
        }
    }
    pub const fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
            Self::C => 2,
            Self::D => 3,
            Self::F => 4,
        }
    }
    pub const fn base(self) -> u32 {
        match self {
            Self::A => crate::memory_map::GPIOA_BASE,
            Self::B => crate::memory_map::GPIOB_BASE,
            Self::C => crate::memory_map::GPIOC_BASE,
            Self::D => crate::memory_map::GPIOD_BASE,
            Self::F => crate::memory_map::GPIOF_BASE,
        }
    }
}
impl GpioPortInstance for PortId {
    fn capabilities(self) -> GpioPortCapabilities {
        let (moder, ospeedr, pupdr, pads) = match self {
            Self::A => (0xebff_ffff, 0x0c00_0000, 0x2400_0000, 0xffff),
            Self::B | Self::C => (0xffff_ffff, 0, 0, 0xffff),
            Self::D => (0xffff_ffff, 0, 0, 0x037f),
            Self::F => (0xffff_ffff, 0, 0, 0x0007),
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
