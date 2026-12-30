//! IO_BANK0 (GPIO function select) shared by RP-family SoCs.
//!
//! Parameterized over the MMIO base and pin count: RP2040 has 30 pins at
//! 0x40014000, RP2350 has 48 pins at 0x40028000. Register layout
//! (GPIOx_STATUS / GPIOx_CTRL pairs, 8 bytes per pin) is identical.

use std::collections::HashMap;

/// FUNCSEL values used by Phase C:
/// - 5 = SIO (default after reset)
/// - 6 = PIO0
/// - 7 = PIO1
/// - 8 = PIO2 (RP2350 only)
///
/// These constants are SoC-agnostic; an RP2040 IO_BANK0 will simply never
/// see FUNCSEL=8 in practice because RP2040 has no PIO2.
/// Source: RP2350 datasheet §9.5 (GPIO function table), RP2040 datasheet §2.19.
pub const FUNCSEL_SIO: u8 = 5;
pub const FUNCSEL_PWM: u8 = 4;
pub const FUNCSEL_PIO0: u8 = 6;
pub const FUNCSEL_PIO1: u8 = 7;
pub const FUNCSEL_PIO2: u8 = 8;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct IoBank0 {
    /// MMIO base address of the 4KB register block.
    base: u32,
    /// FUNCSEL per pin. Default is 0x1F (NULL function at reset).
    funcsel: Vec<u8>,
    /// Pin bits grouped by FUNCSEL value.
    // Cache: rebuilt from restored per-pin FUNCSEL values.
    #[serde(skip)]
    func_mask: [u64; 32],
    #[serde(skip)]
    overrides: [Override; 4],
    #[serde(skip)]
    active: u64,
    /// Generic readback for non-FUNCSEL registers.
    #[serde(with = "mimop_core::state::sorted_u32_map")]
    registers: HashMap<u32, u32>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Override {
    force: u64,
    xor: u64,
}

impl Override {
    #[inline]
    fn apply(self, pins: u64) -> u64 {
        (pins & !self.force) ^ self.xor
    }
}

// GPIOx_CTRL fields in OUTOVER, OEOVER, INOVER, IRQOVER order (RP2040 §2.19.6.1, RP2350 §9.11).
impl IoBank0 {
    fn update_overrides(&mut self, pin: usize, value: u32) {
        let bit = 1u64 << pin;
        let shifts = if self.pin_count() == 30 {
            [8, 12, 16, 28]
        } else {
            [12, 14, 16, 28]
        };
        self.active &= !bit;
        for (mask, shift) in self.overrides.iter_mut().zip(shifts) {
            let mode = (value >> shift) & 3;
            mask.force = (mask.force & !bit) | if mode >= 2 { bit } else { 0 };
            mask.xor = (mask.xor & !bit) | if mode & 1 != 0 { bit } else { 0 };
            if mode != 0 {
                self.active |= bit;
            }
        }
    }
    #[inline]
    pub fn has_overrides(&self) -> bool {
        self.active != 0
    }
    #[inline]
    pub fn drive(&self, out: u64, oe: u64) -> (u64, u64) {
        (self.overrides[0].apply(out), self.overrides[1].apply(oe))
    }
    #[inline]
    pub fn inputs(&self, pads: u64) -> u64 {
        self.overrides[2].apply(pads)
    }
    pub fn status(&self, pin: u32, out: u64, oe: u64, input: u64) -> u32 {
        let (drive, enable) = self.drive(out, oe);
        let pads = (drive & enable) | (input & !enable);
        let bit = |x: u64| ((x >> pin) & 1) as u32;
        let mut value = bit(drive) << 9
            | bit(enable) << 13
            | bit(pads) << 17
            | bit(self.overrides[3].apply(pads)) << 26;
        if self.pin_count() == 30 {
            value |= bit(out) << 8 | bit(oe) << 12 | bit(self.inputs(pads)) << 19 | bit(pads) << 24;
        }
        value
    }
    pub fn read_with_status(&self, address: u32, source: impl FnOnce() -> (u64, u64, u64)) -> u32 {
        let offset = address - self.base;
        if offset < self.pin_count() as u32 * 8 && offset.is_multiple_of(8) {
            let (out, oe, input) = source();
            self.status(offset / 8, out, oe, input)
        } else {
            self.read(address)
        }
    }

    /// Rebuild the lookup masks after restoring the architectural pin selectors.
    pub fn restore_caches(&mut self) -> bool {
        if self.funcsel.iter().any(|&f| f > 31) || self.funcsel.len() > 64 {
            return false;
        }
        self.func_mask = [0; 32];
        for (pin, &func) in self.funcsel.iter().enumerate() {
            self.func_mask[func as usize] |= 1u64 << pin;
        }
        for pin in 0..self.pin_count() {
            self.update_overrides(pin, self.read(self.base + 4 + 8 * pin as u32));
        }
        true
    }

    /// MMIO base selected by the mounted SoC.
    pub fn base(&self) -> u32 {
        self.base
    }

    /// The configured pin count is fixed by the mounted SoC.
    pub fn pin_count(&self) -> usize {
        self.funcsel.len()
    }

    /// Create the bank for `pin_count` pins at MMIO `base`.
    pub fn new(base: u32, pin_count: usize) -> Self {
        // Reset value: FUNCSEL = 0x1F (null) for all pins.
        // Pre-populate GPIOx_CTRL registers so read-modify-write sees correct reset state.
        let mut registers = HashMap::new();
        for pin in 0..pin_count as u32 {
            let ctrl_offset = 0x004 + pin * 8;
            registers.insert(ctrl_offset, 0x1F);
        }
        Self {
            base,
            funcsel: vec![0x1F; pin_count],
            func_mask: {
                let mut masks = [0; 32];
                masks[0x1F] = if pin_count >= 64 {
                    u64::MAX
                } else {
                    (1u64 << pin_count) - 1
                };
                masks
            },
            overrides: Default::default(),
            active: 0,
            registers,
        }
    }

    #[inline]
    pub fn contains(&self, address: u32) -> bool {
        (self.base..self.base + 0x1000).contains(&address)
    }

    #[inline]
    pub fn read(&self, address: u32) -> u32 {
        let offset = address - self.base;
        // GPIOx_STATUS registers: return 0 (read-only hardware status)
        if offset < (self.funcsel.len() as u32) * 8 && offset.is_multiple_of(8) {
            return 0;
        }
        // All other registers (including GPIOx_CTRL) stored in map
        self.registers.get(&offset).copied().unwrap_or(0)
    }

    pub fn write(&mut self, address: u32, value: u32) {
        let offset = address - self.base;
        // GPIOx_CTRL registers: store full value, also extract FUNCSEL (bits[4:0])
        let ctrl_end = 0x004 + (self.funcsel.len() as u32) * 8;
        if (0x004..ctrl_end).contains(&offset) && (offset - 0x004).is_multiple_of(8) {
            let pin = ((offset - 0x004) / 8) as usize;
            self.update_overrides(pin, value);
            let new_funcsel = (value & 0x1F) as u8;
            let old_funcsel = self.funcsel[pin];
            if old_funcsel != new_funcsel {
                if pin < 64 {
                    let bit = 1u64 << pin;
                    self.func_mask[old_funcsel as usize] &= !bit;
                    self.func_mask[new_funcsel as usize] |= bit;
                }
                self.funcsel[pin] = new_funcsel;
            }
        }
        self.registers.insert(offset, value);
    }

    /// Get FUNCSEL for a specific pin.
    #[inline]
    pub fn funcsel(&self, pin: usize) -> u8 {
        if pin < self.funcsel.len() {
            self.funcsel[pin]
        } else {
            0x1F
        }
    }

    #[inline]
    pub fn func_mask(&self, funcsel: u8) -> u64 {
        self.func_mask[(funcsel & 0x1F) as usize]
    }
}

impl mimop_core::state::RestoreState for IoBank0 {
    fn validate_restored(&self) -> Result<(), mimop_core::state::StateError> {
        if self.funcsel.len() <= 64 && self.funcsel.iter().all(|&f| f <= 31) {
            Ok(())
        } else {
            Err(mimop_core::state::StateError::InvalidState(
                "IoBank0 state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
#[cfg(test)]
mod tests {
    use super::IoBank0;

    #[test]
    fn func_masks_track_register_writes() {
        for pin_count in [30usize, 48] {
            let base = 0x4001_4000;
            let mut bank = IoBank0::new(base, pin_count);
            let check = |bank: &IoBank0| {
                for funcsel in 0..32u8 {
                    let expected = (0..pin_count).fold(0u64, |mask, pin| {
                        mask | (u64::from(bank.funcsel(pin) == funcsel) << pin)
                    });
                    assert_eq!(bank.func_mask(funcsel), expected);
                    assert_eq!(bank.func_mask(funcsel | 0xE0), expected);
                }
            };
            check(&bank);
            for step in 0..256u32 {
                let pin = (step as usize * 17) % pin_count;
                let ctrl = base + 4 + pin as u32 * 8;
                let value = (step.wrapping_mul(13) ^ (step >> 2)) & 0x1F;
                bank.write(ctrl, 0xAB00 | value);
                bank.write(ctrl, 0xCD00 | value); // same FUNCSEL, different upper bits
                bank.write(ctrl - 4, step); // STATUS
                bank.write(base + 0x300 + step * 4, step); // other register
                check(&bank);
            }
        }
    }
}

#[cfg(test)]
mod override_tests {
    use super::*;
    use proptest::prelude::*;
    proptest! {
    #[test]
    fn overrides_match_independent_pins(ctrl in prop::collection::vec(any::<u32>(),48), out:u64, oe:u64, input:u64) {
        check_pins(&ctrl,out,oe,input);
    }
    }
    fn check_pins(ctrl: &[u32], out: u64, oe: u64, input: u64) {
        for count in [30, 48] {
            let mut bank = IoBank0::new(0, count);
            for (pin, &value) in ctrl.iter().take(count).enumerate() {
                bank.write(pin as u32 * 8 + 4, !value);
                bank.write(pin as u32 * 8 + 4, value);
            }
            for _ in 0..2 {
                let (o, e) = bank.drive(out, oe);
                let pads = (o & e) | (input & !e);
                for (pin, &v) in ctrl.iter().take(count).enumerate() {
                    let bit = |x: u64| ((x >> pin) & 1) as u32;
                    let apply = |x: u32, s: u32| match (v >> s) & 3 {
                        0 => x,
                        1 => x ^ 1,
                        2 => 0,
                        _ => 1,
                    };
                    let a = apply(bit(out), if count == 30 { 8 } else { 12 });
                    let b = apply(bit(oe), if count == 30 { 12 } else { 14 });
                    let p = if b == 1 { a } else { bit(input) };
                    let i = apply(p, 16);
                    assert_eq!((bit(o), bit(e), bit(bank.inputs(pads))), (a, b, i));
                    let mut status = a << 9 | b << 13 | p << 17 | apply(p, 28) << 26;
                    if count == 30 {
                        status |= bit(out) << 8 | bit(oe) << 12 | i << 19 | p << 24;
                    }
                    assert_eq!(bank.status(pin as u32, out, oe, input), status);
                }
                assert!(bank.restore_caches());
            }
        }
    }
}
