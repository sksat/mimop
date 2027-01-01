//! GPIO pad and register model (RM0383 §8). Floating inputs read low in IDR.
//! Pads missing from `GpioPortCapabilities::pads` (F411 PH2–PH15) are not bonded out,
//! yet their register bits remain writable.
use crate::ip::merge;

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
    /// G0 bit-reset register (RM0444 GPIO chapter).
    pub const BRR: u32 = 0x28;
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
    /// Whether this instance implements BRR at offset 0x28.
    pub brr: bool,
}

/// Instance data required by the GPIO engine.
pub trait GpioPortInstance:
    Copy + Eq + core::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned
{
    /// Static capability table of this instance.
    fn capabilities(self) -> GpioPortCapabilities;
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

/// Gathers bits 0, 2, 4, … of a register with two bits for each pin.
fn even_bits(value: u32) -> u16 {
    let mut bits = value & 0x5555_5555;
    bits = (bits | bits >> 1) & 0x3333_3333;
    bits = (bits | bits >> 2) & 0x0f0f_0f0f;
    bits = (bits | bits >> 4) & 0x00ff_00ff;
    (bits | bits >> 8) as u16
}

/// GPIO registers, lock state, and external pad hooks.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GpioPort<P> {
    id: P,
    regs: [u32; 10],
    external: [Option<bool>; 16],
    af: [Option<bool>; 16],
    phase: u8,
    lock: u16,
    locked: bool,
}

impl<P: GpioPortInstance> GpioPort<P> {
    /// Writable register bits (RM0383 §8.4).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::MODER | reg::OSPEEDR | reg::PUPDR | reg::BSRR | reg::AFRL | reg::AFRH => u32::MAX,
            reg::BRR => 0xffff,
            reg::OTYPER | reg::ODR => 0xffff,
            reg::LCKR => 0x1ffff,
            _ => 0,
        }
    }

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
            reg::BSRR | reg::BRR => 0,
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
        if offset == reg::BRR {
            if self.id.capabilities().brr {
                self.regs[reg::ODR as usize / 4] &= !(value & lanes & 0xffff);
            }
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
        if matches!(offset, reg::AFRL | reg::AFRH) {
            // The mux disconnects the previous function; the new one drives
            // the pad when the SoC routes its outputs.
            let changed = self.regs[register_index] ^ next_value;
            let first = if offset == reg::AFRH { 8 } else { 0 };
            for nibble in 0..8 {
                if changed & (15 << (nibble * 4)) != 0 {
                    self.af[first + nibble] = None;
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

    /// Preserve high impedance when exporting peripheral outputs to a board link.
    pub fn af_output(&self, pin: usize) -> Option<bool> {
        self.af.get(pin).copied().flatten()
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

    /// SPI chip-select wire levels, independent of the digital input buffer.
    pub fn cs_levels(&self) -> u16 {
        crate::ip::spi_cs::resolve_cs(self.drive(), &self.external)
    }

    /// Resolved Schmitt-trigger input levels (RM0383 §8.3).
    pub fn pad_levels(&self) -> u16 {
        self.pad_levels_with(|_| None)
    }

    /// [`Self::pad_levels`] with the present level of alternate-function outputs
    /// that the caller derives instead of storing. Callers sample every
    /// instruction, so `output` is asked only for pins in that mode.
    pub fn pad_levels_with(&self, output: impl Fn(usize) -> Option<bool>) -> u16 {
        let config = |offset: u32| self.regs[offset as usize / 4];
        let (moder, pupdr) = (config(reg::MODER), config(reg::PUPDR));
        let (low, high) = (even_bits(moder), even_bits(moder >> 1));
        let bonded = self.id.capabilities().pads;
        let mut driven = low & !high & bonded;
        let mut level = config(reg::ODR) as u16 & driven;
        let mut alternate = high & !low & bonded;
        while alternate != 0 {
            let pin = alternate.trailing_zeros() as usize;
            alternate &= alternate - 1;
            if let Some(high) = output(pin).or(self.af[pin]) {
                driven |= 1 << pin;
                level |= u16::from(high) << pin;
            }
        }
        // A high open-drain output releases the pad.
        driven &= !(level & config(reg::OTYPER) as u16);
        let pull_up = even_bits(pupdr) & !even_bits(pupdr >> 1) & bonded;
        let (mut wired, mut wire) = (0, 0);
        for (pin, external) in self.external.iter().enumerate() {
            wired |= u16::from(external.is_some()) << pin;
            wire |= u16::from(*external == Some(true)) << pin;
        }
        let released = wire | (pull_up & !wired);
        ((level & driven) | (released & !driven)) & !(low & high)
    }
}

impl<P> mimop::state::RestoreState for GpioPort<P>
where
    P: GpioPortInstance,
{
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
