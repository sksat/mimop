//! RM0433 §11.4. STM32H743ZITx.xml bonds only PH0 and PH1 beyond A–G.
//! Unbonded registers remain accessible. Clock gating is RAZ/WI like F411.
pub use essiun_st_ip::gpio::{GpioPortCapabilities, GpioPortInstance, PinDrive, reg};
pub type GpioPort = essiun_st_ip::gpio::GpioPort<PortId>;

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

impl GpioPortInstance for PortId {
    fn capabilities(self) -> GpioPortCapabilities {
        let (moder, ospeedr, pupdr) = match self {
            Self::A => (0xabff_ffff, 0x0c00_0000, 0x6400_0000),
            Self::B => (0xffff_febf, 0xc0, 0x100),
            _ => (u32::MAX, 0, 0),
        };
        let pads = match self {
            Self::H => 3,
            Self::I | Self::J | Self::K => 0,
            _ => u16::MAX,
        };
        GpioPortCapabilities {
            moder,
            ospeedr,
            pupdr,
            pads,
            brr: false,
        }
    }
}

pub type Pad = (PortId, usize);

pub fn pad_key((port, pin): Pad) -> u16 {
    assert!(pin < 16);
    (port as u16) * 16 + pin as u16
}
