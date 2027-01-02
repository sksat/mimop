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

use mimop::bus::{BusAccessor, BusError};

const SRAM_BASE: u32 = 0x0100;
const SRAM_SIZE: usize = 2048;
const SRAM_END: u32 = SRAM_BASE + SRAM_SIZE as u32; // 0x0900

/// ATmega328P data bus.
///
/// I/O register reads/writes are dispatched to peripheral handlers via callbacks
/// set by the system. Unhandled I/O registers return 0
/// on read and silently ignore writes.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Atmega328pBus {
    /// Register file shadow (0x00-0x1F).
    /// Refreshed around slow instructions; fast instructions leave it stale.
    /// For live register values use `Atmega328pSystem::read_memory_u64` or
    /// `Board::read_memory` rather than this mirror.
    pub reg_shadow: [u8; 32],
    /// SRAM (2KB).
    #[serde(with = "mimop::state::array")]
    sram: [u8; SRAM_SIZE],
    /// I/O + extended I/O register space (0x20-0xFF, 224 bytes).
    /// Index 0 = address 0x20 (I/O reg 0).
    #[serde(with = "mimop::state::array")]
    io_regs: [u8; 224],
    /// Dirty flags: tracks which I/O registers were written during execution.
    /// Used by system to detect UDR0 writes, PINx toggles, etc.
    #[serde(with = "mimop::state::array")]
    io_dirty: [bool; 224],
    /// Snapshot of I/O register values before instruction execution.
    #[serde(with = "mimop::state::array")]
    io_pre_snapshot: [u8; 224],
    /// PINx write accumulator for toggle semantics.
    /// When PINx is written via SBI/OUT, the written value is stored here
    /// (not in io_regs). System sync uses this for write-1-to-toggle.
    /// Index: 0=PINB(0x23), 1=PINC(0x26), 2=PIND(0x29).
    pinx_written: [u8; 3],
    pinx_dirty: [bool; 3],
    /// Dirty flags for register file (0x00-0x1F) bus writes.
    pub reg_dirty: [bool; 32],
    /// Tracks reads of Timer1 16-bit register low bytes during execution.
    /// AVR TEMP latch triggers on low-byte read: [0]=TCNT1L(0x84), [1]=ICR1L(0x86).
    timer1_low_read: [bool; 2],
    /// Tracks whether UDR0 (0xC6) was read during execution.
    /// Used to advance the USART RX FIFO after instruction completes.
    udr0_was_read: bool,
    /// Tracks reads of the ADC result low/high bytes during execution.
    /// AVR atomic-read latch triggers on ADCL read; ADCH read releases it.
    /// [0]=ADCL(0x78), [1]=ADCH(0x79).
    adc_result_read: [bool; 2],
    /// Tracks reads of SPI status/data registers during execution.
    /// SPIF/WCOL clear sequence: read SPSR (arms) then access SPDR (completes).
    /// [0]=SPSR(0x4D), [1]=SPDR(0x4E).
    spi_reg_read: [bool; 2],
}

impl Atmega328pBus {
    #[cold]
    pub(crate) fn discard_frozen_accesses(&mut self, stopped: u8) {
        use crate::system::frozen;
        for (i, dirty) in self.io_dirty.iter_mut().enumerate() {
            if *dirty && frozen(stopped, i as u32 + 0x20) {
                *dirty = false;
            }
        }
        if frozen(stopped, 0x84) {
            self.timer1_low_read = [false; 2];
        }
        if frozen(stopped, 0x78) {
            self.adc_result_read = [false; 2];
        }
        if frozen(stopped, 0xc6) {
            self.udr0_was_read = false;
        }
        if frozen(stopped, 0x4d) {
            self.spi_reg_read = [false; 2];
        }
    }
    pub const SRAM_FAULT_BASE: u64 = 0x100;
    pub const SRAM_FAULT_LEN: u64 = 0x800;

    pub fn inject_sram_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        if !(Self::SRAM_FAULT_BASE..Self::SRAM_FAULT_BASE + Self::SRAM_FAULT_LEN).contains(&addr)
            || xor == 0
        {
            return Err(InputError::InvalidArgument(format!(
                "SRAM XOR at {addr:#x}"
            )));
        }
        self.sram[(addr - Self::SRAM_FAULT_BASE) as usize] ^= xor;
        Ok(())
    }
    pub fn reset(&mut self, registers: &[u8; 32]) {
        *self = Self {
            sram: self.sram,
            reg_shadow: *registers,
            ..Self::new()
        };
    }
    /// Architectural SRAM, excluding the per-instruction I/O mirror.
    pub(crate) fn debug_sram(&self) -> &[u8; SRAM_SIZE] {
        &self.sram
    }
    pub fn new() -> Self {
        let mut io_regs = [0; 224];
        // OSCCAL takes the calibration byte of the signature row (section 9.12.1).
        io_regs[0x66 - 0x20] = crate::flash_controller::OSCCAL_CALIBRATION;
        Self {
            reg_shadow: [0; 32],
            sram: [0; SRAM_SIZE],
            io_regs,
            io_dirty: [false; 224],
            io_pre_snapshot: [0; 224],
            pinx_written: [0; 3],
            pinx_dirty: [false; 3],
            reg_dirty: [false; 32],
            timer1_low_read: [false; 2],
            udr0_was_read: false,
            adc_result_read: [false; 2],
            spi_reg_read: [false; 2],
        }
    }

    /// Clear all dirty flags and snapshot I/O state. Called before each instruction.
    pub fn clear_dirty(&mut self) {
        self.io_dirty = [false; 224];
        self.io_pre_snapshot = self.io_regs;
        self.pinx_written = [0; 3];
        self.pinx_dirty = [false; 3];
        self.reg_dirty = [false; 32];
        self.timer1_low_read = [false; 2];
        self.udr0_was_read = false;
        self.adc_result_read = [false; 2];
        self.spi_reg_read = [false; 2];
    }

    /// Get PINx toggle mask. Written value is used directly as the toggle mask
    /// per AVR spec: "Writing '1' to PINxn toggles PORTxn."
    /// Returns (dirty, toggle_mask).
    pub fn pinx_toggle(&self, port_index: usize) -> (bool, u8) {
        if port_index < 3 && self.pinx_dirty[port_index] {
            (true, self.pinx_written[port_index])
        } else {
            (false, 0)
        }
    }

    /// Get bits that were newly set in an I/O register during the last instruction.
    /// Returns `written_value & ~pre_snapshot_value` — only bits that went 0→1.
    pub fn io_newly_set_bits(&self, addr: u32) -> u8 {
        let idx = (addr - 0x20) as usize;
        if idx < self.io_regs.len() {
            self.io_regs[idx] & !self.io_pre_snapshot[idx]
        } else {
            0
        }
    }

    /// Whether the I/O register at data address `addr` (0x20..=0xFF) was
    /// written during the last instruction.
    pub fn is_io_dirty(&self, addr: u32) -> bool {
        let idx = (addr - 0x20) as usize;
        self.io_dirty.get(idx).copied().unwrap_or(false)
    }

    /// Check if a Timer1 16-bit register low byte was read during the last instruction.
    /// index: 0=TCNT1L, 1=ICR1L.
    pub fn timer1_low_was_read(&self, index: usize) -> bool {
        self.timer1_low_read.get(index).copied().unwrap_or(false)
    }

    /// Check if UDR0 (0xC6) was read during the last instruction.
    pub fn udr0_was_read(&self) -> bool {
        self.udr0_was_read
    }

    /// Check if an ADC result byte was read during the last instruction.
    /// index: 0=ADCL(0x78), 1=ADCH(0x79).
    pub fn adc_result_was_read(&self, index: usize) -> bool {
        self.adc_result_read.get(index).copied().unwrap_or(false)
    }

    /// Check if an SPI status/data register was read during the last instruction.
    /// index: 0=SPSR(0x4D), 1=SPDR(0x4E).
    pub fn spi_reg_was_read(&self, index: usize) -> bool {
        self.spi_reg_read.get(index).copied().unwrap_or(false)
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

    /// Side-effect-free byte read of the raw per-instruction bus mirror.
    /// Use `Atmega328pSystem::read_memory_u64` for a live architectural view.
    ///
    /// Unlike [`BusAccessor::read8`], this does not update read-sensitive
    /// flags (`timer1_low_read`, `udr0_was_read`). Returns `None` for
    /// unmapped addresses.
    pub fn peek_u8(&self, address: u32) -> Option<u8> {
        match address {
            0x0000..=0x001F => Some(self.reg_shadow[address as usize]),
            0x0020..=0x00FF => Some(self.io_read(address)),
            SRAM_BASE..SRAM_END => {
                let offset = (address - SRAM_BASE) as usize;
                Some(self.sram[offset])
            }
            _ => None,
        }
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
            0x0020..=0x00FF => {
                // Track Timer1 low-byte reads for TEMP latch
                match address {
                    0x4D => self.spi_reg_read[0] = true,    // SPSR
                    0x4E => self.spi_reg_read[1] = true,    // SPDR
                    0x78 => self.adc_result_read[0] = true, // ADCL
                    0x79 => self.adc_result_read[1] = true, // ADCH
                    0x84 => self.timer1_low_read[0] = true, // TCNT1L
                    0x86 => self.timer1_low_read[1] = true, // ICR1L
                    0xC6 => self.udr0_was_read = true,      // UDR0
                    _ => {}
                }
                Ok(self.io_read(address))
            }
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
                // Intercept PINx writes for toggle semantics
                let pinx_index = match address {
                    0x23 => Some(0), // PINB
                    0x26 => Some(1), // PINC
                    0x29 => Some(2), // PIND
                    _ => None,
                };
                if let Some(pi) = pinx_index {
                    // Don't write to io_regs; store the written value separately
                    self.pinx_written[pi] = value;
                    self.pinx_dirty[pi] = true;
                } else {
                    self.io_write(address, value);
                }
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

impl mimop::state::RestoreState for Atmega328pBus {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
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
        bus.write8(&ctx, 0x08FF, 0xAB).unwrap();
        assert_eq!(bus.read8(&ctx, 0x08FF).unwrap(), 0xAB);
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
