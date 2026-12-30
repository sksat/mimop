//! GPIO IP engine lives in `mimop_stm32_common::ip::gpio`; this module holds F411 instance data.
pub use mimop_stm32_common::ip::gpio::*;

pub type GpioPort = mimop_stm32_common::ip::gpio::GpioPort<PortId>;

// F411 instance data.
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
    /// Port H.
    H,
}

impl PortId {
    /// Bus order of modelled ports.
    pub const ALL: [Self; 6] = [Self::A, Self::B, Self::C, Self::D, Self::E, Self::H];

    /// Index into the bus GPIO array.
    pub const fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
            Self::C => 2,
            Self::D => 3,
            Self::E => 4,
            Self::H => 5,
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
            Self::H => map::GPIOH_BASE,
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
            Self::H => PeripheralId::GpioH,
        }
    }
}

impl PortId {
    /// F411 power-on state and implemented pads (RM0383 §8.4).
    pub const fn capabilities(self) -> GpioPortCapabilities {
        match self {
            Self::A => GpioPortCapabilities {
                moder: 0xa800_0000,
                ospeedr: 0x0c00_0000,
                pupdr: 0x6400_0000,
                pads: 0xffff,
                brr: false,
            },
            Self::B => GpioPortCapabilities {
                moder: 0x280,
                ospeedr: 0xc0,
                pupdr: 0x100,
                pads: 0xffff,
                brr: false,
            },
            Self::H => GpioPortCapabilities {
                moder: 0,
                ospeedr: 0,
                pupdr: 0,
                pads: 0x0003,
                brr: false,
            },
            _ => GpioPortCapabilities {
                moder: 0,
                ospeedr: 0,
                pupdr: 0,
                pads: 0xffff,
                brr: false,
            },
        }
    }
}

impl GpioPortInstance for PortId {
    fn capabilities(self) -> GpioPortCapabilities {
        PortId::capabilities(self)
    }
}

pub type Pad = (PortId, usize);

pub fn pad_key((port, pin): Pad) -> u16 {
    assert!(pin < 16);
    (port.index() * 16 + pin) as u16
}
