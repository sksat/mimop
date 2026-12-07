//! Debug MCU registers (RM0383 §23.6).
use crate::merge;

/// Register offsets (RM0383).
pub mod reg {
    /// IDCODE offset (RM0383 §23.6).
    pub const IDCODE: u32 = 0x00;
    /// CR offset (RM0383 §23.6).
    pub const CR: u32 = 0x04;
    /// APB1FZ offset (RM0383 §23.6).
    pub const APB1FZ: u32 = 0x08;
    /// APB2FZ offset (RM0383 §23.6).
    pub const APB2FZ: u32 = 0x0c;
}

// RM0383 §23.6: debug and freeze control fields.
const CR_WRITABLE: u32 = 0xe7;
const APB1FZ_WRITABLE: u32 = 0x00e0_1c0f;
const APB2FZ_WRITABLE: u32 = 0x0007_0001;

/// Debug identification and freeze controls.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Dbgmcu {
    regs: [u32; 4],
}

impl Default for Dbgmcu {
    fn default() -> Self {
        Self::new()
    }
}

impl Dbgmcu {
    /// Writable debug and freeze bits (RM0383 §23.6).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::CR => CR_WRITABLE,
            reg::APB1FZ => APB1FZ_WRITABLE,
            reg::APB2FZ => APB2FZ_WRITABLE,
            _ => 0,
        }
    }

    /// Power-on state, including F411 device ID and revision A.
    pub fn new() -> Self {
        Self {
            regs: [0x1000_6431, 0, 0, 0],
        }
    }

    /// Read a register; reserved addresses read zero.
    pub fn read(&self, offset: u32) -> u32 {
        self.regs.get((offset / 4) as usize).copied().unwrap_or(0)
    }

    /// Write selected byte lanes; reserved bits are ignored.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let mask = match offset {
            reg::CR => CR_WRITABLE,
            reg::APB1FZ => APB1FZ_WRITABLE,
            reg::APB2FZ => APB2FZ_WRITABLE,
            _ => 0,
        };
        if let Some(register) = self.regs.get_mut((offset / 4) as usize) {
            *register = merge(*register, value, lanes, mask);
        }
    }
}
