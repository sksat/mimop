//! Debug MCU registers (RM0383 §23.6).
use crate::{
    chip::{F4Chip, Stm32f411},
    merge,
};
pub type Dbgmcu = F4Dbgmcu<Stm32f411>;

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

/// Debug identification and freeze controls.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct F4Dbgmcu<C: F4Chip> {
    #[serde(skip)]
    chip: std::marker::PhantomData<C>,
    regs: [u32; 4],
}

impl<C: F4Chip> Default for F4Dbgmcu<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: F4Chip> F4Dbgmcu<C> {
    /// Writable debug and freeze bits (RM0383 §23.6).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::CR => C::DBGMCU_WRITABLE[0],
            reg::APB1FZ => C::DBGMCU_WRITABLE[1],
            reg::APB2FZ => C::DBGMCU_WRITABLE[2],
            _ => 0,
        }
    }

    /// Power-on state, including device ID and revision.
    pub fn new() -> Self {
        Self {
            chip: std::marker::PhantomData,
            regs: [C::DBGMCU_IDCODE, 0, 0, 0],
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
