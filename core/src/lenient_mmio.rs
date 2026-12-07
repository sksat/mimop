//! Backing state and diagnostics for opt-in unmodelled-MMIO register semantics.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// CPU-only fallback selected when a bus view is constructed.
pub trait MmioFallback {
    const ENABLED: bool;
    fn read(&mut self, address: u32, width: u8) -> Option<u32>;
    fn write(&mut self, address: u32, width: u8, value: u32) -> bool;
    fn claims(&self, address: u32) -> bool;
}

#[derive(Default)]
pub struct StrictMmio;

impl MmioFallback for StrictMmio {
    const ENABLED: bool = false;
    fn read(&mut self, _: u32, _: u8) -> Option<u32> {
        None
    }
    fn write(&mut self, _: u32, _: u8, _: u32) -> bool {
        false
    }
    fn claims(&self, _: u32) -> bool {
        false
    }
}

/// Whether an unmodelled peripheral access faults or uses plain-register semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
