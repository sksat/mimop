//! STM32F1 GPIO (RM0008 §9.1–9.2). AFIO routing belongs to the SoC.
//! Output speed is retained for readback without modelling slew rates.

use crate::ip::{gpio::PinDrive, merge};

/// Register offsets from the port base (RM0008 §9.2).
pub mod reg {
    pub const CRL: u32 = 0x00;
    pub const CRH: u32 = 0x04;
    pub const IDR: u32 = 0x08;
    pub const ODR: u32 = 0x0c;
    pub const BSRR: u32 = 0x10;
    pub const BRR: u32 = 0x14;
    pub const LCKR: u32 = 0x18;
}

/// Lock key (RM0008 §9.2.7).
pub mod bit {
    pub const LCKR_LCKK: u32 = 1 << 16;
}

use bit::LCKR_LCKK;

/// Instance-specific reset configuration and package bonding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpioF1PortCapabilities {
    /// Reset configuration for pins 0–7.
    pub crl: u32,
    /// Reset configuration for pins 8–15.
    pub crh: u32,
    /// Unbonded pins retain writable registers but have no electrical connections.
    pub pads: u16,
}

/// SoC-owned port identity.
pub trait GpioF1PortInstance:
    Copy + Eq + core::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned
{
    fn capabilities(self) -> GpioF1PortCapabilities;
}

/// Decoded MODE/CNF and, for biased inputs, ODR (RM0008 §9.2.1–2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinMode {
    Analog,
    InputFloating,
    InputPull { up: bool },
    Reserved,
    OutputGp { open_drain: bool },
    OutputAf { open_drain: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum LockPhase {
    Idle,
    ExpectZero(u16),
    ExpectOne,
    ExpectRead,
    Locked,
}

/// GPIO registers, LCKR handshake and pad connections.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GpioF1Port<P> {
    id: P,
    crl: u32,
    crh: u32,
    odr: u16,
    lock: u16,
    phase: LockPhase,
    external: [Option<bool>; 16],
    af: [Option<bool>; 16],
    forced: [Option<PinDrive>; 16],
}

impl<P: GpioF1PortInstance> GpioF1Port<P> {
    /// Power-on state with all external connections released.
    pub fn new(id: P) -> Self {
        let caps = id.capabilities();
        Self {
            id,
            crl: caps.crl,
            crh: caps.crh,
            odr: 0,
            lock: 0,
            phase: LockPhase::Idle,
            external: [None; 16],
            af: [None; 16],
            forced: [None; 16],
        }
    }

    /// Peripheral reset preserves host and peripheral connections.
    pub fn reset_registers(&mut self, id: P) {
        *self = Self {
            external: self.external,
            af: self.af,
            forced: self.forced,
            ..Self::new(id)
        };
    }

    /// Register widths and legal lock phases are enforced by their serialized types.
    pub fn valid_saved_state(&self, expected_id: P) -> bool {
        self.id == expected_id
    }

    /// Writable register bits (RM0008 §9.2).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::CRL | reg::CRH | reg::BSRR => u32::MAX,
            reg::ODR | reg::BRR => 0xffff,
            reg::LCKR => 0x1ffff,
            _ => 0,
        }
    }

    /// Observer view without advancing the lock handshake.
    pub fn config(&self, offset: u32) -> u32 {
        match offset {
            reg::CRL => self.crl,
            reg::CRH => self.crh,
            reg::IDR => self.pad_levels().into(),
            reg::ODR => self.odr.into(),
            reg::LCKR => {
                u32::from(self.lock)
                    | if self.phase == LockPhase::Locked {
                        LCKR_LCKK
                    } else {
                        0
                    }
            }
            _ => 0,
        }
    }

    /// Full-width register read.
    pub fn read(&mut self, offset: u32) -> u32 {
        self.read_lanes(offset, u32::MAX)
    }

    /// Returns the whole word for bus extraction. The first full LCKR read
    /// returns LCKK=0 and commits the lock. Subsequent reads confirm LCKK=1.
    /// A partial access aborts a pending sequence (RM0008 §9.2.7). The APB
    /// bridge of the F103 widens every access, so only direct callers see this.
    pub fn read_lanes(&mut self, offset: u32, lanes: u32) -> u32 {
        let value = self.config(offset);
        if offset == reg::LCKR && self.phase != LockPhase::Locked {
            self.phase = if lanes == u32::MAX && self.phase == LockPhase::ExpectRead {
                LockPhase::Locked
            } else {
                LockPhase::Idle
            };
        }
        value
    }

    /// Word-aligned value and bit mask of selected byte lanes.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let selected = value & lanes;
        match offset {
            reg::CRL | reg::CRH => {
                let (cr, pins) = if offset == reg::CRL {
                    (&mut self.crl, self.lock)
                } else {
                    (&mut self.crh, self.lock >> 8)
                };
                let mut writable = u32::MAX;
                if self.phase == LockPhase::Locked {
                    for i in 0..8 {
                        if pins & (1 << i) != 0 {
                            writable &= !(0xf << (4 * i));
                        }
                    }
                }
                *cr = merge(*cr, value, lanes, writable);
            }
            reg::ODR => {
                self.odr = merge(self.odr.into(), value, lanes, Self::writable_mask(offset)) as u16
            }
            // BS takes priority over simultaneous BR (RM0008 §9.2.5).
            reg::BSRR => self.odr = (self.odr & !((selected >> 16) as u16)) | selected as u16,
            reg::BRR => self.odr &= !(selected as u16),
            reg::LCKR => self.write_lock(value, lanes),
            _ => {}
        }
    }

    fn write_lock(&mut self, value: u32, lanes: u32) {
        use LockPhase::*;
        if self.phase == Locked {
            return;
        }
        if lanes != u32::MAX {
            self.phase = Idle;
            return;
        }
        let bits = value as u16;
        // RM0008 §9.2.7: the first key samples the sequence mask, but
        // only a write with LCKK clear changes the visible LCKy bits.
        let key = value & LCKR_LCKK != 0;
        self.phase = match (self.phase, key) {
            (Idle, true) => ExpectZero(bits),
            (ExpectZero(pins), false) if pins == bits => ExpectOne,
            (ExpectOne, true) if self.lock == bits => ExpectRead,
            _ => Idle,
        };
        if !key {
            self.lock = bits;
        }
    }

    /// SoC routing view for pin 0–15, independent of package bonding.
    pub fn pin_mode(&self, pin: usize) -> PinMode {
        let cr = if pin < 8 { self.crl } else { self.crh };
        let field = (cr >> (4 * (pin % 8))) & 15;
        let open_drain = field & 4 != 0;
        match field {
            0 => PinMode::Analog,
            4 => PinMode::InputFloating,
            8 => PinMode::InputPull {
                up: self.odr & (1 << pin) != 0,
            },
            12 => PinMode::Reserved,
            1..=7 => PinMode::OutputGp { open_drain },
            _ => PinMode::OutputAf { open_drain },
        }
    }

    /// The SoC should halt immediately after a CRL/CRH write if this returns
    /// Some. The query sees the stored fields after lane and lock filtering,
    /// including unbonded pins, and stays asserted until all reserved inputs
    /// are cleared. Until then they resolve like floating inputs.
    pub fn unsupported(&self) -> Option<&'static str> {
        (0..16)
            .any(|pin| self.pin_mode(pin) == PinMode::Reserved)
            .then_some("GPIO reserved input configuration (MODE=00, CNF=11)")
    }

    fn bonded(&self, pin: usize) -> bool {
        pin < 16 && self.id.capabilities().pads & (1 << pin) != 0
    }

    /// Host drive, with None releasing the pad.
    pub fn set_external(&mut self, pin: usize, level: Option<bool>) {
        if self.bonded(pin) {
            self.external[pin] = level;
        }
    }

    /// Host drives independent of the current pin modes.
    pub fn external_inputs(&self) -> [Option<bool>; 16] {
        self.external
    }

    /// RM0008 §9.1.4 assigns AF output control to the peripheral. With no
    /// routed output (None), even AF push-pull deterministically releases the pad.
    pub fn set_af_output(&mut self, pin: usize, level: Option<bool>) {
        if self.bonded(pin) {
            self.af[pin] = level;
        }
    }

    /// Preserve high impedance when exporting peripheral outputs to a board link.
    pub fn af_output(&self, pin: usize) -> Option<bool> {
        self.af.get(pin).copied().flatten()
    }

    /// Override GPIO control for a system function such as SWJ (RM0008 §9.1.1).
    /// A forced undriven pad still samples external levels through IDR.
    pub fn set_forced_drive(&mut self, pin: usize, drive: Option<PinDrive>) {
        if self.bonded(pin) {
            self.forced[pin] = drive;
        }
    }

    /// Active drive or passive bias before host resolution.
    pub fn drive(&self) -> [PinDrive; 16] {
        std::array::from_fn(|pin| {
            if !self.bonded(pin) {
                return PinDrive::Undriven;
            }
            if let Some(drive) = self.forced[pin] {
                return drive;
            }
            let (level, open_drain) = match self.pin_mode(pin) {
                PinMode::InputPull { up: true } => return PinDrive::PullUp,
                PinMode::InputPull { up: false } => return PinDrive::PullDown,
                PinMode::OutputGp { open_drain } => (Some(self.odr & (1 << pin) != 0), open_drain),
                PinMode::OutputAf { open_drain } => (self.af[pin], open_drain),
                _ => return PinDrive::Undriven,
            };
            match level {
                Some(false) => PinDrive::Low,
                Some(true) if !open_drain => PinDrive::High,
                _ => PinDrive::Undriven,
            }
        })
    }

    /// SPI chip-select wire levels, independent of the digital input buffer.
    pub fn cs_levels(&self) -> u16 {
        crate::ip::spi_cs::resolve_cs(self.drive(), &self.external)
    }

    /// Active drive wins over host drive, then bias. Unbiased floating pads
    /// resolve low. Analog mode disables the digital input buffer.
    pub fn pad_levels(&self) -> u16 {
        let mut levels = 0;
        for (pin, drive) in self.drive().into_iter().enumerate() {
            if !self.bonded(pin)
                || (self.forced[pin].is_none() && self.pin_mode(pin) == PinMode::Analog)
            {
                continue;
            }
            let high = match drive {
                PinDrive::High => true,
                PinDrive::Low => false,
                PinDrive::PullUp => self.external[pin].unwrap_or(true),
                PinDrive::PullDown | PinDrive::Undriven => self.external[pin].unwrap_or(false),
            };
            if high {
                levels |= 1 << pin;
            }
        }
        levels
    }
}

impl<P: GpioF1PortInstance> mimop::state::RestoreState for GpioF1Port<P> {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
