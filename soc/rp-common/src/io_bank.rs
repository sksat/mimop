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
pub const FUNCSEL_PIO0: u8 = 6;
pub const FUNCSEL_PIO1: u8 = 7;
pub const FUNCSEL_PIO2: u8 = 8;

#[derive(Debug, Clone)]
pub struct IoBank0 {
    /// MMIO base address of the 4KB register block.
    base: u32,
    /// FUNCSEL per pin. Default is 0x1F (NULL function at reset).
    funcsel: Vec<u8>,
    /// Generic readback for non-FUNCSEL registers.
    registers: HashMap<u32, u32>,
}

impl IoBank0 {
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
            self.funcsel[pin] = (value & 0x1F) as u8;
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
}
