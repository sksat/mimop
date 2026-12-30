//! RM0433 §11.4.
//! Unbonded registers remain accessible. Clock gating is RAZ/WI like F411.
use crate::Package;
pub use mimop_stm32_common::ip::gpio::{GpioPortCapabilities, GpioPortInstance, PinDrive, reg};
pub type GpioPort = mimop_stm32_common::ip::gpio::GpioPort<BondedPort>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PortId {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
}

impl PortId {
    pub const ALL: [Self; 11] = [
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::E,
        Self::F,
        Self::G,
        Self::H,
        Self::I,
        Self::J,
        Self::K,
    ];
    pub const fn base(self) -> u32 {
        crate::memory_map::GPIOA_BASE + 0x400 * self as u32
    }
}

impl Package {
    pub fn pads(self, port: PortId) -> u16 {
        match (self, port) {
            (Self::Lqfp144, PortId::H) => 3,
            (Self::Lqfp144, PortId::I | PortId::J | PortId::K) => 0,
            (Self::Tfbga240, PortId::K) => 0xff,
            _ => u16::MAX,
        }
    }
    pub fn bond(self, port: PortId) -> BondedPort {
        BondedPort {
            port,
            pads: self.pads(port),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BondedPort {
    port: PortId,
    // Every pad sample reads the mask, so it is stored instead of the package.
    pads: u16,
}

impl GpioPortInstance for BondedPort {
    fn capabilities(self) -> GpioPortCapabilities {
        let (moder, ospeedr, pupdr) = match self.port {
            PortId::A => (0xabff_ffff, 0x0c00_0000, 0x6400_0000),
            PortId::B => (0xffff_febf, 0xc0, 0x100),
            _ => (u32::MAX, 0, 0),
        };
        GpioPortCapabilities {
            moder,
            ospeedr,
            pupdr,
            pads: self.pads,
            brr: false,
        }
    }
}

pub type Pad = (PortId, usize);

pub fn pad_key((port, pin): Pad) -> u16 {
    assert!(pin < 16);
    (port as u16) * 16 + pin as u16
}
