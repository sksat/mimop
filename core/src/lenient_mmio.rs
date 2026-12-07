//! Backing state and diagnostics for opt-in unmodelled-MMIO register semantics.

use std::collections::BTreeMap;
use std::fmt;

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

/// Direction retained in a block's first-access diagnostic.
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

/// The first lenient access to one peripheral block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LenientMmioWarning {
    pub block_name: &'static str,
    pub block_base: u32,
    pub first_address: u32,
    pub direction: MmioAccessDirection,
    /// Access size in bytes: 1, 2, or 4.
    pub width: u8,
}

impl fmt::Display for LenientMmioWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "lenient MMIO: unmodelled peripheral {} ({:#010x}) treated as plain registers; first access: {}{} at {:#010x}",
            self.block_name,
            self.block_base,
            self.direction,
            self.width * 8,
            self.first_address
        )
    }
}

/// Word-addressed values plus first-access records shared by all bus masters
/// for which a SoC enables lenient mode.
#[derive(Debug, Clone, Default)]
pub struct LenientMmio {
    values: BTreeMap<u32, u32>,
    warnings: Vec<LenientMmioWarning>,
}

impl LenientMmio {
    pub fn read(&self, word_addr: u32) -> u32 {
        self.values.get(&word_addr).copied().unwrap_or(0)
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

    /// Records only the first access; block base is the identity used for deduplication.
    pub fn record_access(
        &mut self,
        block_name: &'static str,
        block_base: u32,
        first_address: u32,
        direction: MmioAccessDirection,
        width: u8,
    ) {
        if self
            .warnings
            .iter()
            .any(|warning| warning.block_base == block_base)
        {
            return;
        }
        self.warnings.push(LenientMmioWarning {
            block_name,
            block_base,
            first_address,
            direction,
            width,
        });
    }

    pub fn warnings(&self) -> &[LenientMmioWarning] {
        &self.warnings
    }

    pub fn warning_lines(&self) -> Vec<String> {
        self.warnings.iter().map(ToString::to_string).collect()
    }

    /// Chip reset clears register values but retains diagnostics from earlier firmware execution.
    pub fn clear_values(&mut self) {
        self.values.clear();
    }

    /// Firmware reload starts a fresh diagnostic and register history.
    pub fn clear_all(&mut self) {
        self.values.clear();
        self.warnings.clear();
    }
}
