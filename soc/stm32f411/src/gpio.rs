//! GPIO pad and register model (RM0383 §8). Floating inputs resolve low.
//! F411 port H has only PH0/PH1 pads; all GPIOH registers remain writable.
use crate::merge;

/// Register offsets (RM0383).
pub mod reg {
    /// MODER offset (RM0383 §8.4).
    pub const MODER: u32 = 0x00;
    /// OTYPER offset (RM0383 §8.4).
    pub const OTYPER: u32 = 0x04;
    /// OSPEEDR offset (RM0383 §8.4).
    pub const OSPEEDR: u32 = 0x08;
    /// PUPDR offset (RM0383 §8.4).
    pub const PUPDR: u32 = 0x0c;
    /// IDR offset (RM0383 §8.4).
    pub const IDR: u32 = 0x10;
    /// ODR offset (RM0383 §8.4).
    pub const ODR: u32 = 0x14;
    /// BSRR offset (RM0383 §8.4).
    pub const BSRR: u32 = 0x18;
    /// LCKR offset (RM0383 §8.4).
    pub const LCKR: u32 = 0x1c;
    /// AFRL offset (RM0383 §8.4).
    pub const AFRL: u32 = 0x20;
    /// AFRH offset (RM0383 §8.4).
    pub const AFRH: u32 = 0x24;
}

/// GPIO lock bit (RM0383 §8.4.8).
pub mod bit {
    pub const LCKR_LCKK: u32 = 1 << 16;
}

/// Power-on register values and physically implemented pads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpioPortCapabilities {
    /// MODER power-on value.
    pub moder: u32,
    /// OSPEEDR power-on value.
    pub ospeedr: u32,
    /// PUPDR power-on value.
    pub pupdr: u32,
    /// Bit n set when pad n is bonded out.
    pub pads: u16,
}

/// Instance data required by the GPIO engine.
pub trait GpioPortInstance:
    Copy + Eq + core::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned
{
    /// Static capability table of this instance.
    fn capabilities(self) -> GpioPortCapabilities;
}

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
            },
            Self::B => GpioPortCapabilities {
                moder: 0x280,
                ospeedr: 0xc0,
                pupdr: 0x100,
                pads: 0xffff,
            },
            Self::H => GpioPortCapabilities {
                moder: 0,
                ospeedr: 0,
                pupdr: 0,
                pads: 0x0003,
            },
            _ => GpioPortCapabilities {
                moder: 0,
                ospeedr: 0,
                pupdr: 0,
                pads: 0xffff,
            },
        }
    }
}

impl GpioPortInstance for PortId {
    fn capabilities(self) -> GpioPortCapabilities {
        PortId::capabilities(self)
    }
}

/// Observable pad drive state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PinDrive {
    /// Push-pull or open-drain low.
    Low,
    /// Push-pull high.
    High,
    /// No active drive or bias.
    Undriven,
    /// No active drive; internal pull-up biases the pad.
    PullUp,
    /// No active drive; internal pull-down biases the pad.
    PullDown,
}

/// GPIO registers, lock state, and external pad hooks.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GpioPort<P = PortId> {
    id: P,
    regs: [u32; 10],
    external: [Option<bool>; 16],
    af: [Option<bool>; 16],
    phase: u8,
    lock: u16,
    locked: bool,
}

impl GpioPort<PortId> {
    /// Writable register bits (RM0383 §8.4).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::MODER | reg::OSPEEDR | reg::PUPDR | reg::BSRR | reg::AFRL | reg::AFRH => u32::MAX,
            reg::OTYPER | reg::ODR => 0xffff,
            reg::LCKR => 0x1ffff,
            _ => 0,
        }
    }
}

impl<P: GpioPortInstance> GpioPort<P> {
    /// SoC integration: verify the restored instance identity and lock handshake phase.
    pub fn valid_saved_state(&self, expected: P) -> bool {
        self.id == expected && self.phase <= 4
    }

    /// Power-on port state, including debug pin modes (RM0383 §8.4).
    pub fn new(id: P) -> Self {
        let mut r = [0; 10];
        let caps = id.capabilities();
        r[reg::MODER as usize / 4] = caps.moder;
        r[reg::OSPEEDR as usize / 4] = caps.ospeedr;
        r[reg::PUPDR as usize / 4] = caps.pupdr;
        Self {
            id,
            regs: r,
            external: [None; 16],
            af: [None; 16],
            phase: 0,
            lock: 0,
            locked: false,
        }
    }

    /// Restore peripheral registers and lock state while retaining pad connections.
    pub fn reset_registers(&mut self, id: P) {
        let reset = Self::new(id);
        self.regs = reset.regs;
        self.phase = 0;
        self.lock = 0;
        self.locked = false;
    }

    /// Side-effect-free configuration register view for alternate-function routing.
    pub fn config(&self, offset: u32) -> u32 {
        self.regs[offset as usize / 4]
    }

    /// Register read; IDR follows resolved pad levels and BSRR is write-only.
    pub fn read(&mut self, offset: u32) -> u32 {
        self.read_lanes(offset, u32::MAX)
    }

    /// SoC integration: pass the actual byte-lane mask; only a full-width final LCKR read completes the RM0383 §8.4.8 handshake.
    pub fn read_lanes(&mut self, offset: u32, lanes: u32) -> u32 {
        match offset {
            reg::IDR => self.pad_levels() as u32,
            reg::BSRR => 0,
            reg::LCKR => {
                if lanes != u32::MAX && !self.locked {
                    self.phase = 0;
                    self.regs[reg::LCKR as usize / 4] &= !(bit::LCKR_LCKK);
                } else if self.phase == 3 {
                    self.locked = true;
                    self.phase = 4;
                    self.regs[reg::LCKR as usize / 4] = self.lock as u32 | bit::LCKR_LCKK;
                } else if self.phase != 4 {
                    self.phase = 0;
                }
                self.regs[reg::LCKR as usize / 4]
            }
            _ => self.regs.get((offset / 4) as usize).copied().unwrap_or(0),
        }
    }

    /// Selected byte lanes of an AHB1 write.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        if offset == reg::BSRR {
            let set_bits = value & lanes & 0xffff;
            let clear_bits = (value & lanes) >> 16 & 0xffff;
            self.regs[reg::ODR as usize / 4] =
                (self.regs[reg::ODR as usize / 4] & !clear_bits) | set_bits;
            return;
        }
        if offset == reg::IDR {
            return;
        }
        if offset == reg::LCKR {
            if lanes != u32::MAX {
                self.phase = 0;
                return;
            }
            if self.locked {
                return;
            }
            let bits = (value & 0xffff) as u16;
            let lock_key = value & bit::LCKR_LCKK != 0;
            self.phase = match (self.phase, lock_key, bits == self.lock) {
                (0, true, _) => {
                    self.lock = bits;
                    1
                }
                (1, false, true) => 2,
                (2, true, true) => 3,
                _ => 0,
            };
            self.regs[reg::LCKR as usize / 4] = if self.phase == 3 {
                bits as u32 | bit::LCKR_LCKK
            } else {
                bits as u32
            };
            return;
        }
        let mask = match offset {
            reg::MODER | reg::OSPEEDR | reg::PUPDR | reg::AFRL | reg::AFRH => u32::MAX,
            reg::OTYPER | reg::ODR => 0xffff,
            _ => 0,
        };
        if mask == 0 {
            return;
        }
        let register_index = (offset / 4) as usize;
        let mut next_value = merge(self.regs[register_index], value, lanes, mask);
        if self.locked
            && matches!(
                offset,
                reg::MODER | reg::OTYPER | reg::OSPEEDR | reg::PUPDR | reg::AFRL | reg::AFRH
            )
        {
            for pin in 0..16 {
                if self.lock & (1 << pin) != 0 {
                    let field = match offset {
                        reg::MODER | reg::OSPEEDR | reg::PUPDR => 3u32 << (pin * 2),
                        reg::OTYPER => 1u32 << pin,
                        reg::AFRL if pin < 8 => 15u32 << (pin * 4),
                        reg::AFRH if pin >= 8 => 15u32 << ((pin - 8) * 4),
                        _ => 0,
                    };
                    next_value = (next_value & !field) | (self.regs[register_index] & field)
                }
            }
        }
        self.regs[register_index] = next_value;
    }

    /// Set an externally driven level, or release the pin.
    pub fn set_external(&mut self, pin: usize, level: Option<bool>) {
        if pin < 16 && (self.id.capabilities().pads & (1 << pin) != 0) {
            self.external[pin] = level
        }
    }

    /// SoC integration: inspect external pad drives without changing their ownership.
    pub fn external_inputs(&self) -> [Option<bool>; 16] {
        self.external
    }

    /// Set an alternate-function output level, or release it.
    pub fn set_af_output(&mut self, pin: usize, level: Option<bool>) {
        if pin < 16 && (self.id.capabilities().pads & (1 << pin) != 0) {
            self.af[pin] = level
        }
    }

    /// Active drive or passive pull for each pad.
    pub fn drive(&self) -> [PinDrive; 16] {
        std::array::from_fn(|pin| {
            if self.id.capabilities().pads & (1 << pin) == 0 {
                return PinDrive::Undriven;
            }
            let mode = (self.regs[reg::MODER as usize / 4] >> (pin * 2)) & 3;
            let level = match mode {
                1 => Some(self.regs[reg::ODR as usize / 4] & (1 << pin) != 0),
                2 => self.af[pin],
                _ => None,
            };
            match level {
                Some(false) => PinDrive::Low,
                Some(true) if self.regs[reg::OTYPER as usize / 4] & (1 << pin) == 0 => {
                    PinDrive::High
                }
                _ => match (self.regs[reg::PUPDR as usize / 4] >> (pin * 2)) & 3 {
                    1 if mode != 3 => PinDrive::PullUp,
                    2 if mode != 3 => PinDrive::PullDown,
                    _ => PinDrive::Undriven,
                },
            }
        })
    }

    /// Resolved Schmitt-trigger input levels (RM0383 §8.3).
    pub fn pad_levels(&self) -> u16 {
        let mut out = 0;
        let drive = self.drive();
        for (pin, level) in drive.iter().enumerate() {
            let mode = (self.regs[reg::MODER as usize / 4] >> (pin * 2)) & 3;
            if mode == 3 {
                continue;
            }
            let high = match level {
                PinDrive::High => true,
                PinDrive::Low => false,
                PinDrive::PullUp => self.external[pin].unwrap_or(true),
                PinDrive::PullDown | PinDrive::Undriven => self.external[pin].unwrap_or(false),
            };
            if high {
                out |= 1 << pin
            }
        }
        out
    }
}

impl essiun_core::state::RestoreState for GpioPort {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
