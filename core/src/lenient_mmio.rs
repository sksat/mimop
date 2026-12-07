//! Backing state and diagnostics for opt-in unmodelled-MMIO register semantics.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

mod bus;
pub use bus::{LenientBus, LenientPolicy};

/// Whether an unmodelled peripheral access faults or uses plain-register semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum MmioPolicy {
    #[default]
    Strict,
    Lenient,
}

/// Atomic-alias operation applied to the addressed lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MmioWriteKind {
    Normal,
    Xor,
    Set,
    Clr,
}

/// Direction retained in a register's first-access diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MmioAccessDirection {
    Read,
    Write,
}

impl fmt::Display for MmioAccessDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read => f.write_str("read"),
            Self::Write => f.write_str("write"),
        }
    }
}

/// The first lenient access to one canonical register word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LenientMmioWarning {
    pub block_name: &'static str,
    pub block_base: u32,
    pub address: u32,
    pub first_address: u32,
    pub direction: MmioAccessDirection,
    /// Access size in bytes: 1, 2, or 4.
    pub width: u8,
    pub first_tick: u64,
    pub pc: u32,
}

impl fmt::Display for LenientMmioWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "lenient MMIO: unmodelled register {:#010x} in {} ({:#010x}) treated as a plain register; first access: {}{} at {:#010x}, tick {}, pc {:#010x}",
            self.address,
            self.block_name,
            self.block_base,
            self.direction,
            self.width * 8,
            self.first_address,
            self.first_tick,
            self.pc,
        )
    }
}

/// Word-addressed values plus first-access records shared by all bus masters
/// for which a SoC enables lenient mode.
#[derive(Debug, Clone, Default)]
pub struct LenientMmio {
    values: BTreeMap<u32, u32>,
    reset_values: &'static [(u32, u32)],
    warnings: Vec<LenientMmioWarning>,
    warned_registers: BTreeSet<u32>,
    suppress_warnings: bool,
}

impl LenientMmio {
    /// Use the SoC's documented reset values for words without an explicit write.
    /// The table must be sorted by word address and contain no duplicate addresses.
    pub fn with_reset_values(reset_values: &'static [(u32, u32)]) -> Self {
        Self {
            reset_values,
            ..Self::default()
        }
    }

    pub fn read(&self, word_addr: u32) -> u32 {
        self.values.get(&word_addr).copied().unwrap_or_else(|| {
            self.reset_values
                .binary_search_by_key(&word_addr, |(address, _)| *address)
                .map_or(0, |index| self.reset_values[index].1)
        })
    }

    pub fn write(&mut self, word_addr: u32, value: u32, lane_mask: u32, kind: MmioWriteKind) {
        let current = self.read(word_addr);
        let transformed = match kind {
            MmioWriteKind::Normal => value,
            MmioWriteKind::Xor => current ^ value,
            MmioWriteKind::Set => current | value,
            MmioWriteKind::Clr => current & !value,
        };
        let merged = (current & !lane_mask) | (transformed & lane_mask);
        self.values.insert(word_addr, merged);
    }

    /// Record one diagnostic per stored register word, retaining the first access.
    pub fn record_access(
        &mut self,
        block_name: &'static str,
        block_base: u32,
        address: u32,
        first_address: u32,
        direction: MmioAccessDirection,
        width: u8,
        first_tick: u64,
        pc: u32,
    ) {
        if self.suppress_warnings {
            return;
        }
        if !self.warned_registers.insert(address) {
            return;
        }
        self.warnings.push(LenientMmioWarning {
            block_name,
            block_base,
            address,
            first_address,
            direction,
            width,
            first_tick,
            pc,
        });
    }

    /// Run a host access against stored values without adding diagnostics.
    pub fn without_warning_records<T>(&mut self, access: impl FnOnce(&mut Self) -> T) -> T {
        let previous = std::mem::replace(&mut self.suppress_warnings, true);
        let result = access(self);
        self.suppress_warnings = previous;
        result
    }

    pub fn warnings(&self) -> &[LenientMmioWarning] {
        &self.warnings
    }

    pub fn warning_lines(&self) -> Vec<String> {
        self.warnings.iter().map(ToString::to_string).collect()
    }

    /// Chip reset restores documented reset values but retains execution diagnostics.
    pub fn clear_values(&mut self) {
        self.values.clear();
    }

    /// Firmware reload starts a fresh diagnostic and register history.
    pub fn clear_all(&mut self) {
        self.values.clear();
        self.warnings.clear();
        self.warned_registers.clear();
    }
}

/// Saved lenient register values and ordered first-access diagnostics.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LenientMmioState {
    pub values: BTreeMap<u32, u32>,
    pub warnings: Vec<LenientMmioWarningState>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LenientMmioWarningState {
    pub block_name: String,
    pub block_base: u32,
    pub address: u32,
    pub first_address: u32,
    pub direction: MmioAccessDirection,
    pub width: u8,
    pub first_tick: u64,
    pub pc: u32,
}

impl LenientMmio {
    pub fn to_state(&self) -> LenientMmioState {
        LenientMmioState {
            values: self.values.clone(),
            warnings: self
                .warnings
                .iter()
                .map(|warning| LenientMmioWarningState {
                    block_name: warning.block_name.to_owned(),
                    block_base: warning.block_base,
                    address: warning.address,
                    first_address: warning.first_address,
                    direction: warning.direction,
                    width: warning.width,
                    first_tick: warning.first_tick,
                    pc: warning.pc,
                })
                .collect(),
        }
    }

    pub fn from_state(
        state: LenientMmioState,
        reset_values: &'static [(u32, u32)],
        block_for_address: impl Fn(u32) -> Option<(&'static str, u32, u32)>,
    ) -> Result<Self, crate::state::StateError> {
        use crate::state::{RestoreState, StateError};
        let mut store = Self::with_reset_values(reset_values);
        for &address in state.values.keys() {
            if address & 3 != 0
                || block_for_address(address).is_none_or(|(_, _, word)| word != address)
            {
                return Err(StateError::InvalidState(
                    "lenient MMIO value address is unknown".into(),
                ));
            }
        }
        store.values = state.values;
        for warning in state.warnings {
            let Some((name, base, word_address)) = block_for_address(warning.first_address) else {
                return Err(StateError::InvalidState(
                    "lenient MMIO block is unknown".into(),
                ));
            };
            if name != warning.block_name
                || base != warning.block_base
                || word_address != warning.address
            {
                return Err(StateError::InvalidState(
                    "lenient MMIO block mismatch".into(),
                ));
            }
            store.warnings.push(LenientMmioWarning {
                block_name: name,
                block_base: base,
                address: warning.address,
                first_address: warning.first_address,
                direction: warning.direction,
                width: warning.width,
                first_tick: warning.first_tick,
                pc: warning.pc,
            });
        }
        store.validate_restored()?;
        store.rebuild_caches();
        Ok(store)
    }
}

impl crate::state::RestoreState for LenientMmio {
    fn validate_restored(&self) -> Result<(), crate::state::StateError> {
        use crate::state::StateError;
        let mut keys = BTreeSet::new();
        for warning in &self.warnings {
            if warning.address & 3 != 0
                || !matches!(warning.width, 1 | 2 | 4)
                || !keys.insert(warning.address)
            {
                return Err(StateError::InvalidState(
                    "invalid or duplicate lenient MMIO record".into(),
                ));
            }
        }
        Ok(())
    }

    fn rebuild_caches(&mut self) {
        self.warned_registers = self
            .warnings
            .iter()
            .map(|warning| warning.address)
            .collect();
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;
    use crate::state::StateError;

    fn lookup(address: u32) -> Option<(&'static str, u32, u32)> {
        (0x4000_0000..0x4000_4000).contains(&address).then_some((
            "BLOCK",
            0x4000_0000,
            address & !3,
        ))
    }

    #[test]
    fn state_postcard_layout_is_pinned() {
        let state = LenientMmioState {
            values: BTreeMap::from([(0x4000_0010, 0x1234_5678)]),
            warnings: [MmioAccessDirection::Read, MmioAccessDirection::Write]
                .into_iter()
                .enumerate()
                .map(|(index, direction)| LenientMmioWarningState {
                    block_name: "BLOCK".into(),
                    block_base: 0x4000_0000,
                    address: 0x4000_0010 + index as u32 * 4,
                    first_address: 0x4000_0010 + index as u32 * 4,
                    direction,
                    width: 4,
                    first_tick: 7 + index as u64,
                    pc: 0x100 + index as u32 * 2,
                })
                .collect(),
        };
        let hex = postcard::to_allocvec(&state)
            .unwrap()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(
            hex,
            "019080808004f8acd191010205424c4f434b808080800490808080049080808004000407800205424c4f434b8080808004948080800494808080040104088202",
            "lenient MMIO postcard layout changed"
        );
    }

    #[test]
    fn rejects_unknown_blocks_and_duplicate_records() {
        let mut store = LenientMmio::default();
        store.record_access(
            "BLOCK",
            0x4000_0000,
            0x4000_0010,
            0x4000_0010,
            MmioAccessDirection::Read,
            4,
            1,
            0x100,
        );
        let mut state = store.to_state();
        state.warnings[0].block_name = "OTHER".into();
        assert!(matches!(
            LenientMmio::from_state(state, &[], lookup),
            Err(StateError::InvalidState(_))
        ));
        let mut state = store.to_state();
        state.warnings.push(state.warnings[0].clone());
        assert!(matches!(
            LenientMmio::from_state(state, &[], lookup),
            Err(StateError::InvalidState(_))
        ));
        let restored = LenientMmio::from_state(store.to_state(), &[], lookup).unwrap();
        assert_eq!(restored.warning_lines(), store.warning_lines());
    }
}
