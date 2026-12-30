//! LQFP48 bonding (DS5319 Table 5) and GPIO reset state (RM0008 Rev 21 §9.2).
pub use mimop_stm32_common::ip::{gpio::PinDrive, gpio_f1::*};
pub type GpioPort = GpioF1Port<PortId>;
/// Available GPIO port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PortId {
    /// Port A.
    A,
    /// Port B.
    B,
    /// Port C.
    C,
    /// Port D.
    D,
    /// Port E.
    E,
}

impl PortId {
    /// Bus order of modelled ports.
    pub const ALL: [Self; 5] = [Self::A, Self::B, Self::C, Self::D, Self::E];

    /// Index into the bus GPIO array.
    pub const fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
            Self::C => 2,
            Self::D => 3,
            Self::E => 4,
        }
    }

    /// Memory-mapped base address.
    pub const fn base(self) -> u32 {
        use crate::memory_map as map;
        match self {
            Self::A => map::GPIOA_BASE,
            Self::B => map::GPIOB_BASE,
            Self::C => map::GPIOC_BASE,
            Self::D => map::GPIOD_BASE,
            Self::E => map::GPIOE_BASE,
        }
    }

    /// RCC identity of the port.
    pub const fn peripheral_id(self) -> crate::rcc::PeripheralId {
        use crate::rcc::PeripheralId;
        match self {
            Self::A => PeripheralId::GpioA,
            Self::B => PeripheralId::GpioB,
            Self::C => PeripheralId::GpioC,
            Self::D => PeripheralId::GpioD,
            Self::E => PeripheralId::GpioE,
        }
    }
}

impl PortId {
    pub const fn capabilities(self) -> GpioF1PortCapabilities {
        GpioF1PortCapabilities {
            crl: 0x44444444,
            crh: 0x44444444,
            pads: match self {
                Self::A | Self::B => !0,
                Self::C => 0xe000,
                Self::D => 3,
                Self::E => 0,
            },
        }
    }
}

impl GpioF1PortInstance for PortId {
    fn capabilities(self) -> GpioF1PortCapabilities {
        self.capabilities()
    }
}

pub type Pad = (PortId, usize);

pub fn pad_key((port, pin): Pad) -> u16 {
    assert!(pin < 16);
    (port as u16) * 16 + pin as u16
}
