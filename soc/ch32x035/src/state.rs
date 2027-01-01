//! Portable snapshots for direct ELF execution.
use super::*;
use mimop::state::{StateError, StateMeta, decode_state, encode_state};

const ID: &str = "ch32x035f7p6";
const SCHEMA: u32 = 20;

impl System {
    /// Encode a self-contained checkpoint including flash and pending observations.
    pub fn save_state(&self) -> Result<Vec<u8>, StateError> {
        encode_state(
            StateMeta {
                id: ID,
                variant: &[],
                schema_version: SCHEMA,
                firmware_fingerprint: None,
            },
            self,
        )
    }

    /// Check the envelope and architectural invariants before resuming.
    pub fn from_state(bytes: &[u8]) -> Result<Self, StateError> {
        let (header, mut system): (_, Self) = decode_state(bytes, ID, SCHEMA)?;
        if !header.variant.is_empty() || !system.valid_cable() || !system.valid_cpu() {
            return Err(StateError::InvalidState("CH32X035 checkpoint".into()));
        }
        Ok(system)
    }
    pub(crate) fn valid_cpu(&mut self) -> bool {
        !(!self.hart.valid_state()
            || !self.bus.valid_state(self.now)
            || self.next_cpu < self.now
            || self.next_cpu - self.now >= self.bus.div()
            || self.entry & 1 != 0
            || (elf::flash_offset(self.entry).is_none()
                && self.entry.wrapping_sub(elf::SRAM) >= 20480))
    }
}
