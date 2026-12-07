//! Power control registers (RM0383 §5.4).
use crate::merge;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// STM32 power control register state.
pub struct Pwr {
    cr: u32,
    csr: u32,
}

impl Pwr {
    /// Create reset power control registers.
    pub fn new() -> Self {
        Self { cr: 0x8000, csr: 0 }
    }
    /// Writable bits at a power control register offset.
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 0x0030_efff,
            4 => 0x300,
            _ => 0,
        }
    }
    /// Read a power control register.
    pub fn read(&self, offset: u32, pll_on: bool) -> u32 {
        match offset {
            0 => self.cr,
            4 => self.csr | if pll_on { 1 << 14 } else { 0 },
            _ => 0,
        }
    }
    /// Write a power control register.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32, pll_on: bool) {
        match offset {
            0 => {
                if value & lanes & (1 << 2) != 0 {
                    self.csr &= !(1 << 0);
                }
                if value & lanes & (1 << 3) != 0 {
                    self.csr &= !(1 << 1);
                }
                let mask = Self::writable_mask(0) & !0xc & if pll_on { !0xc000 } else { !0 };
                self.cr = merge(self.cr, value, lanes, mask);
            }
            4 => self.csr = merge(self.csr, value, lanes, 0x0000_0300),
            _ => {}
        }
    }
}

impl Default for Pwr {
    fn default() -> Self {
        Self::new()
    }
}
