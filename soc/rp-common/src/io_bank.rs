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
    /// Generic readback for non-FUNCSEL registers.
    #[serde(with = "essiun_core::state::sorted_u32_map")]
    registers: HashMap<u32, u32>,
}

impl IoBank0 {
    /// Rebuild the lookup masks after restoring the architectural pin selectors.
    pub fn restore_caches(&mut self) -> bool {
        if self.funcsel.iter().any(|&f| f > 31) || self.funcsel.len() > 64 {
            return false;
        }
        self.func_mask = [0; 32];
        for (pin, &func) in self.funcsel.iter().enumerate() {
            self.func_mask[func as usize] |= 1u64 << pin;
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

impl essiun_core::state::RestoreState for IoBank0 {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        if self.funcsel.len() <= 64 && self.funcsel.iter().all(|&f| f <= 31) {
            Ok(())
        } else {
            Err(essiun_core::state::StateError::InvalidState(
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
