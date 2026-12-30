//! Portable snapshots for direct ELF execution.
use super::*;
use mimop_core::state::{StateError, StateMeta, decode_state, encode_state};

const ID: &str = "ch32x035f7p6";
const SCHEMA: u32 = 5;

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
        if !header.variant.is_empty()
            || !system.hart.valid_state()
            || !system.bus.valid_state(system.now)
            || system.next_cpu < system.now
            || system.next_cpu - system.now >= system.bus.div()
            || system.entry & 1 != 0
            || (elf::flash_offset(system.entry).is_none()
                && system.entry.wrapping_sub(elf::SRAM) >= 20480)
        {
            return Err(StateError::InvalidState("CH32X035 checkpoint".into()));
        }
        Ok(system)
    }
}
