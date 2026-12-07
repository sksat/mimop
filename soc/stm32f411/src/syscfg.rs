//! System configuration register bank (RM0383 §7.2).
use crate::merge;

/// SYSCFG register bank and GPIO interrupt mux (RM0383 §7.2).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Syscfg {
    regs: [u32; 9],
}

impl Syscfg {
    /// Power-on register state (RM0383 §7.2).
    pub fn new() -> Self {
        Self { regs: [0; 9] }
    }
    /// Writable bits of each register (RM0383 §7.2; STM32F411 SVD).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 3,
            4 => 1 << 16,
            8 | 12 | 16 | 20 => 0xffff,
            // CMPCR.CMP_PD is writable; READY is derived by hardware (RM0383 §7.2.7).
            32 => 1,
            _ => 0,
        }
    }
    /// Read a register, returning zero for reserved offsets (RM0383 §7.2).
    pub fn read(&self, offset: u32) -> u32 {
        self.regs.get((offset / 4) as usize).copied().unwrap_or(0)
    }
    /// Write selected byte lanes; report a non-flash alias request (RM0383 §7.2.1).
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) -> bool {
        let Some(old) = self.regs.get((offset / 4) as usize).copied() else {
            return false;
        };
        let next = merge(old, value, lanes, Self::writable_mask(offset));
        if offset == 0 && next & 3 != 0 {
            return true;
        }
        self.regs[(offset / 4) as usize] = if offset == 32 {
            // The compensation cell is ready as soon as enabled in this zero-latency model.
            (next & 1) | ((next & 1) << 8)
        } else {
            next
        };
        false
    }
    /// Selected GPIO port code for an EXTI line (RM0383 §7.2.3–6).
    pub fn port_code(&self, line: usize) -> u32 {
        (self.regs[2 + line / 4] >> ((line % 4) * 4)) & 15
    }
}

impl Default for Syscfg {
    fn default() -> Self {
        Self::new()
    }
}
