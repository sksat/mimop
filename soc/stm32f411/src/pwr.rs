//! Power control registers (RM0383 §5.4).
use crate::merge;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
/// STM32 power control register state.
pub struct Pwr {
    cr: u32,
    csr: u32,
}

impl Pwr {
    /// Create reset power control registers.
    pub fn new() -> Self {
        Self::default()
    }
    /// Writable bits at a power control register offset.
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 0xe3ff,
            4 => 0x300,
            _ => 0,
        }
    }
    /// Read a power control register.
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0 => self.cr,
            4 => self.csr | (1 << 14),
            _ => 0,
        }
    }
    /// Write a power control register.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        match offset {
            0 => self.cr = merge(self.cr, value, lanes, 0x0000_e3ff),
            4 => self.csr = merge(self.csr, value, lanes, 0x0000_0300),
            _ => {}
        }
    }
}
