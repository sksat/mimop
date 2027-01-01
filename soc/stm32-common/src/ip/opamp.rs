//! Operational amplifier with offset trimming (RM0351 §23, RM0433 §29).
//!
//! The manuals give no offset voltage and no trim code. The model is an amplifier whose
//! offset is zero at the factory code, which is the middle of the range.
use serde::{Deserialize, Serialize};

pub const FACTORY_TRIM: u32 = 0x1010;
const TRIM_MASK: u32 = 0x1f1f;
const VDDA_MV: u32 = 3300;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpAmp {
    pub csr: u32,
    /// Trim codes of normal mode and of the low-power or high-speed mode.
    trim: [u32; 2],
}
impl Default for OpAmp {
    fn default() -> Self {
        Self {
            csr: 0,
            trim: [FACTORY_TRIM; 2],
        }
    }
}
impl OpAmp {
    pub fn trim(&self, mode: usize) -> u32 {
        self.trim[mode]
    }
    pub fn write_trim(&mut self, mode: usize, v: u32, lanes: u32) {
        self.trim[mode] = super::merge(self.trim[mode], v, lanes, TRIM_MASK);
    }
    /// True when the code in use cancels the offset of the selected differential pair.
    pub fn trimmed(&self, mode: usize, user: bool, pmos: bool) -> bool {
        let shift = if pmos { 8 } else { 0 };
        let code = |v: u32| v >> shift & 31;
        !user || code(self.trim[mode]) >= code(FACTORY_TRIM)
    }
    pub fn valid(&self, mask: u32) -> bool {
        self.csr & !mask == 0 && self.trim.iter().all(|t| t & !TRIM_MASK == 0)
    }
}

/// Without internal feedback the output saturates unless both inputs are equal. An external
/// network that closes the loop makes them equal: the output then rests at half of VDDA.
pub fn open_loop(pos: u32, neg: u32) -> u32 {
    match pos.cmp(&neg) {
        std::cmp::Ordering::Less => 0,
        std::cmp::Ordering::Equal => VDDA_MV / 2,
        std::cmp::Ordering::Greater => VDDA_MV,
    }
}
