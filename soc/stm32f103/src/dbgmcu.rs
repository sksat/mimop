//! Debug MCU registers (RM0008 Rev 21 §31.6).
use crate::merge;

/// Register offsets (RM0008 Rev 21).
pub mod reg {
    /// IDCODE offset (RM0008 Rev 21 §31.6).
    pub const IDCODE: u32 = 0x00;
    /// CR offset (RM0008 Rev 21 §31.6).
    pub const CR: u32 = 0x04;
}

// RM0008 Rev 21 §31.6: debug and freeze control fields.
const CR_WRITABLE: u32 = 0x003f_ffe7;

/// Debug identification and freeze controls.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Dbgmcu {
    regs: [u32; 2],
}

impl Default for Dbgmcu {
    fn default() -> Self {
        Self::new()
    }
}

impl Dbgmcu {
    /// Writable debug and freeze bits (RM0008 Rev 21 §31.6).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::CR => CR_WRITABLE,
            _ => 0,
        }
    }

    /// Power-on state, including F103 medium-density device ID and revision X/Y.
    pub fn new() -> Self {
        Self {
            regs: [0x2003_6410, 0],
        }
    }

    /// Read a register; reserved addresses read zero.
    pub fn read(&self, offset: u32) -> u32 {
        self.regs.get((offset / 4) as usize).copied().unwrap_or(0)
    }

    /// Write selected byte lanes; reserved bits are ignored.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let mask = Self::writable_mask(offset);
        if let Some(register) = self.regs.get_mut((offset / 4) as usize) {
            *register = merge(*register, value, lanes, mask);
        }
    }
}
