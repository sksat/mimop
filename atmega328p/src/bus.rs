//! ATmega328P data memory bus.
//!
//! Data address space (Harvard: separate from program memory):
//! - 0x0000-0x001F: Register file (R0-R31) — accessed via CPU state directly
//! - 0x0020-0x005F: I/O registers (IN/OUT addresses 0x00-0x3F)
//! - 0x0060-0x00FF: Extended I/O registers
//! - 0x0100-0x08FF: SRAM (2KB)
//!
//! Register file (0x0000-0x001F) is mapped to CPU registers but also accessible
//! via STS/LDS through the data bus. This implementation redirects register file
//! accesses to the `reg_file` slice.

use essiun_core::bus::{BusAccessor, BusError};

const SRAM_BASE: u32 = 0x0100;
const SRAM_SIZE: usize = 2048;
const SRAM_END: u32 = SRAM_BASE + SRAM_SIZE as u32; // 0x0900

/// ATmega328P data bus.
///
/// I/O register reads/writes are dispatched to peripheral handlers via callbacks
/// set by the system. For simplicity in Phase 2, unhandled I/O registers return 0
/// on read and silently ignore writes.
pub struct Atmega328pBus {
    /// Register file shadow (0x00-0x1F).
    /// Synced from/to AvrCpuState::r before/after each instruction execution.
    pub reg_shadow: [u8; 32],
    /// SRAM (2KB).
    sram: [u8; SRAM_SIZE],
    /// I/O + extended I/O register space (0x20-0xFF, 224 bytes).
    /// Index 0 = address 0x20 (I/O reg 0).
    io_regs: [u8; 224],
    /// Dirty flags: tracks which I/O registers were written during execution.
    /// Used by system to detect UDR0 writes, PINx toggles, etc.
    io_dirty: [bool; 224],
    /// Dirty flags for register file (0x00-0x1F) bus writes.
    pub reg_dirty: [bool; 32],
}

impl Atmega328pBus {
    pub fn new() -> Self {
        Self {
            reg_shadow: [0; 32],
            sram: [0; SRAM_SIZE],
            io_regs: [0; 224],
            io_dirty: [false; 224],
            reg_dirty: [false; 32],
        }
    }

    /// Clear all dirty flags. Called before each instruction execution.
    pub fn clear_dirty(&mut self) {
        self.io_dirty = [false; 224];
        self.reg_dirty = [false; 32];
    }

    /// Check if an I/O register was written during the last instruction.
    pub fn is_io_dirty(&self, addr: u32) -> bool {
        let idx = (addr - 0x20) as usize;
        self.io_dirty.get(idx).copied().unwrap_or(false)
    }

    /// Direct read of an I/O register (address 0x20-0xFF).
    pub fn io_read(&self, addr: u32) -> u8 {
        let idx = (addr - 0x20) as usize;
        self.io_regs.get(idx).copied().unwrap_or(0)
    }

    /// Direct write to an I/O register (address 0x20-0xFF).
    pub fn io_write(&mut self, addr: u32, value: u8) {
        let idx = (addr - 0x20) as usize;
        if let Some(reg) = self.io_regs.get_mut(idx) {
            *reg = value;
        }
    }

    /// Mutable reference to the I/O register space.
    pub fn io_regs_mut(&mut self) -> &mut [u8; 224] {
        &mut self.io_regs
    }

    /// Read-only reference to the I/O register space.
    pub fn io_regs(&self) -> &[u8; 224] {
        &self.io_regs
    }
}

impl Default for Atmega328pBus {
    fn default() -> Self {
        Self::new()
    }
}

/// Context for ATmega328P bus accesses (single master, no arbitration).
pub struct AvrBusCtx;

/// BusAccessor implementation for ATmega328P data memory.
///
/// Register file (0x0000-0x001F) accesses go through `reg_file` — a mutable
/// slice borrowed from `AvrCpuState::r`. The system layer is responsible for
/// splitting the borrow correctly.
impl BusAccessor<AvrBusCtx> for Atmega328pBus {
    fn read8(&mut self, _ctx: &AvrBusCtx, address: u32) -> Result<u8, BusError> {
        match address {
            0x0000..=0x001F => Ok(self.reg_shadow[address as usize]),
            // I/O + extended I/O registers
            0x0020..=0x00FF => Ok(self.io_read(address)),
            // SRAM
            SRAM_BASE..SRAM_END => {
                let offset = (address - SRAM_BASE) as usize;
                Ok(self.sram[offset])
            }
            _ => Err(BusError::Unmapped { address }),
        }
    }

    fn read16(&mut self, ctx: &AvrBusCtx, address: u32) -> Result<u16, BusError> {
        let lo = self.read8(ctx, address)?;
        let hi = self.read8(ctx, address + 1)?;
        Ok(u16::from_le_bytes([lo, hi]))
    }

    fn read32(&mut self, ctx: &AvrBusCtx, address: u32) -> Result<u32, BusError> {
        let b0 = self.read8(ctx, address)?;
        let b1 = self.read8(ctx, address + 1)?;
        let b2 = self.read8(ctx, address + 2)?;
        let b3 = self.read8(ctx, address + 3)?;
        Ok(u32::from_le_bytes([b0, b1, b2, b3]))
    }

    fn write8(&mut self, _ctx: &AvrBusCtx, address: u32, value: u8) -> Result<(), BusError> {
        match address {
            0x0000..=0x001F => {
                self.reg_shadow[address as usize] = value;
                self.reg_dirty[address as usize] = true;
                Ok(())
            }
            0x0020..=0x00FF => {
                self.io_write(address, value);
                let idx = (address - 0x20) as usize;
                if idx < self.io_dirty.len() {
                    self.io_dirty[idx] = true;
                }
                Ok(())
            }
            SRAM_BASE..SRAM_END => {
                let offset = (address - SRAM_BASE) as usize;
                self.sram[offset] = value;
                Ok(())
            }
            _ => Err(BusError::Unmapped { address }),
        }
    }

    fn write16(&mut self, ctx: &AvrBusCtx, address: u32, value: u16) -> Result<(), BusError> {
        let bytes = value.to_le_bytes();
        self.write8(ctx, address, bytes[0])?;
        self.write8(ctx, address + 1, bytes[1])?;
        Ok(())
    }

    fn write32(&mut self, ctx: &AvrBusCtx, address: u32, value: u32) -> Result<(), BusError> {
        let bytes = value.to_le_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            self.write8(ctx, address + i as u32, b)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sram_read_write() {
        let mut bus = Atmega328pBus::new();
        let ctx = AvrBusCtx;
        bus.write8(&ctx, 0x0100, 0x42).unwrap();
        assert_eq!(bus.read8(&ctx, 0x0100).unwrap(), 0x42);
    }

    #[test]
    fn sram_boundary() {
        let mut bus = Atmega328pBus::new();
        let ctx = AvrBusCtx;
        // Last SRAM byte
        bus.write8(&ctx, 0x08FF, 0xAB).unwrap();
        assert_eq!(bus.read8(&ctx, 0x08FF).unwrap(), 0xAB);
        // Beyond SRAM
        assert!(bus.read8(&ctx, 0x0900).is_err());
    }

    #[test]
    fn io_register_read_write() {
        let mut bus = Atmega328pBus::new();
        let ctx = AvrBusCtx;
        // PORTB is at data address 0x25 (I/O address 0x05)
        bus.write8(&ctx, 0x25, 0xFF).unwrap();
        assert_eq!(bus.read8(&ctx, 0x25).unwrap(), 0xFF);
    }

    #[test]
    fn extended_io_register() {
        let mut bus = Atmega328pBus::new();
        let ctx = AvrBusCtx;
        // UDR0 at 0xC6 (extended I/O)
        bus.write8(&ctx, 0xC6, 0x48).unwrap();
        assert_eq!(bus.read8(&ctx, 0xC6).unwrap(), 0x48);
    }
}
