// Memory/bus primitives shared across the RP family (X-B1).
pub use mimop_rp_common::bus::{MemoryMap, SimpleBus};
pub use mimop_rp_common::memory;
pub use mimop_rp_common::memory::FlatMemory;
pub use mimop_rp_common::write_kind::{self, WriteKind};

use mimop::bus::{BusAccessor, BusError};

/// Bus master identifier for RP2040.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MasterId {
    Cpu0,
    Cpu1,
    Dma,
}

/// RP2040 memory-region geometry (DESIGN.md §5 / datasheet §2.2).
pub const RP2040_MEMORY_MAP: MemoryMap = MemoryMap {
    rom_base: 0x0000_0000,
    rom_size: 16 * 1024, // 16KB
    xip_base: 0x1000_0000,
    xip_size: 2 * 1024 * 1024, // W25Q16JV, until a board names its flash
    sram_base: 0x2000_0000,
    sram_size: 264 * 1024, // 264KB
};

/// The XIP window holds 16 MiB.
fn valid_flash_size(bytes: usize) -> bool {
    bytes.is_power_of_two() && bytes <= 1 << 24
}

/// Range loads compare written bytes; unrestricted mutation invalidates decoded code.
pub struct FlashMut<'a> {
    bus: &'a mut ArbitratedBus,
}

impl FlashMut<'_> {
    pub fn load(&mut self, address: u32, data: &[u8]) {
        let offset = (address - self.bus.flash().base()) as usize;
        let existing = &self.bus.flash().as_slice()[offset..offset + data.len()];
        if existing != data {
            self.bus.mark_all_stale();
        }
        self.bus.flash_storage_mut().load(address, data);
    }
}

impl std::ops::Deref for FlashMut<'_> {
    type Target = FlatMemory;

    fn deref(&self) -> &Self::Target {
        self.bus.flash()
    }
}

impl std::ops::DerefMut for FlashMut<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.bus.mark_all_stale();
        self.bus.flash_storage_mut()
    }
}

/// Pending invalidation in bus addresses, with an exclusive end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StaleCode {
    #[default]
    All,
    Flash {
        start: u32,
        end: u32,
    },
    Range {
        start: u32,
        end: u32,
    },
}

const CODE_LINE_BYTES: u32 = 32;
const CODE_LINE_COUNT: usize = (264 * 1024) / CODE_LINE_BYTES as usize;

/// Lines of SRAM from which an instruction has entered a decode cache.
#[derive(Clone)]
struct CodeLineMap {
    // Conservative upper bound for writes that could invalidate a decoded instruction.
    highest: u32,
    bits: [u64; CODE_LINE_COUNT.div_ceil(64)],
}

impl Default for CodeLineMap {
    fn default() -> Self {
        Self {
            highest: 0,
            bits: [0; CODE_LINE_COUNT.div_ceil(64)],
        }
    }
}

impl CodeLineMap {
    #[inline]
    fn line(address: u32) -> Option<usize> {
        let offset = address.wrapping_sub(RP2040_MEMORY_MAP.sram_base);
        (offset < RP2040_MEMORY_MAP.sram_size as u32).then_some((offset / CODE_LINE_BYTES) as usize)
    }

    #[inline]
    fn mark_code(&mut self, address: u32, width: u32) {
        let offset = address.wrapping_sub(RP2040_MEMORY_MAP.sram_base);
        if offset >= RP2040_MEMORY_MAP.sram_size as u32 || width == 0 {
            return;
        }
        if address > self.highest {
            self.highest = address | (CODE_LINE_BYTES - 1);
        }
        let first = (offset / CODE_LINE_BYTES) as usize;
        self.bits[first / 64] |= 1u64 << (first % 64);
        if width <= CODE_LINE_BYTES - (address & (CODE_LINE_BYTES - 1)) {
            return;
        }
        self.mark_more_lines(address, width, first);
    }

    #[cold]
    #[inline(never)]
    fn mark_more_lines(&mut self, address: u32, width: u32, first: usize) {
        self.highest = self
            .highest
            .max(address.saturating_add(width - 1) | (CODE_LINE_BYTES - 1));
        let last = Self::line(address.saturating_add(width - 1)).unwrap_or(CODE_LINE_COUNT - 1);
        for line in first + 1..=last {
            self.bits[line / 64] |= 1u64 << (line % 64);
        }
    }

    #[inline]
    fn hits(&self, address: u32, len: u32) -> bool {
        if len == 0 {
            return false;
        }
        let Some(first) = Self::line(address) else {
            return false;
        };
        if self.bits[first / 64] & (1u64 << (first % 64)) != 0 {
            return true;
        }
        if (address & (CODE_LINE_BYTES - 1)) + len <= CODE_LINE_BYTES {
            return false;
        }
        let last = Self::line(address.saturating_add(len - 1)).unwrap_or(CODE_LINE_COUNT - 1);
        let low = u64::MAX << (first % 64);
        let high = u64::MAX >> (63 - last % 64);
        let words = &self.bits[first / 64..=last / 64];
        if words.len() == 1 {
            return words[0] & low & high != 0;
        }
        words[0] & low != 0
            || words[words.len() - 1] & high != 0
            || words[1..words.len() - 1].iter().any(|&bits| bits != 0)
    }

    fn unmark(&mut self, start: u32, end: u32) {
        let line = |addr| ((addr - RP2040_MEMORY_MAP.sram_base) / CODE_LINE_BYTES) as usize;
        for i in line(start)..line(end) {
            self.bits[i / 64] &= !(1u64 << (i % 64));
        }
    }

    fn clear(&mut self) {
        self.highest = 0;
        self.bits.fill(0);
    }
}

// ---------------------------------------------------------------------------
// ArbitratedBus — SimpleBus wrapper with SRAM bank contention tracking
// ---------------------------------------------------------------------------

/// SRAM bank contention tracker with per-master stall tracking.
///
/// RP2040 has 6 independent SRAM banks:
/// - SRAM0-3: 4 × 64KB (word-striped at 0x20000000–0x2003FFFF)
/// - SRAM4: 4KB (0x20040000–0x20040FFF)
/// - SRAM5: 4KB (0x20041000–0x20041FFF)
///
/// Tracks per-tick bank ownership and contention. When multiple masters access
/// the same bank in a single tick, contention is detected: the incoming master
/// is marked as stalled and the contention counter is incremented.
/// uses the stall flags and snapshot/restore to implement bus stalling and
/// rollback for contending masters.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct BankTracker {
    /// Per-bank owner for the current tick. None = free.
    owners: [Option<MasterId>; 6],
    /// Cumulative contention event count (for profiling/testing).
    // Diagnostic counter: ownership and stalls carry the actual bus state.
    #[serde(skip)]
    contention_count: u64,
    /// The master that was stalled (lost contention) this tick. Reset in reset().
    /// Indexed by MasterId discriminant: 0=Cpu0, 1=Cpu1, 2=Dma.
    stalled_masters: [bool; 3],
    /// Set when `owners`/`stalled_masters` may have been mutated since the
    /// last `reset()`. Invariant: `!dirty` implies all owners are `None`
    /// and all stall flags are `false`, so `reset()` can skip the clears.
    /// reset() is called twice per tick; on idle ticks (no SRAM write —
    /// e.g. a firmware loop touching only MMIO) this avoids 2x9 bytes of
    /// unconditional stores per tick (~6% of step_one, 2026-06 profile).
    dirty: bool,
}

impl BankTracker {
    /// Reset all bank ownership and stall flags. Called at the start of each tick.
    /// No-op when nothing was recorded since the last reset.
    pub fn reset(&mut self) {
        if self.dirty {
            self.owners = [None; 6];
            self.stalled_masters = [false; 3];
            self.dirty = false;
        }
    }

    /// Record an access to the given address by the given master.
    /// Returns true if contention was detected (another master already owns this bank).
    /// When contention occurs, the incoming master is marked as stalled.
    pub fn record_access(&mut self, address: u32, master: &MasterId) -> bool {
        if let Some(bank) = Self::bank_index(address) {
            self.dirty = true;
            match self.owners[bank as usize] {
                None => {
                    self.owners[bank as usize] = Some(*master);
                    false
                }
                Some(ref owner) if owner == master => false,
                Some(_) => {
                    self.contention_count += 1;
                    self.mark_stalled(master);
                    true
                }
            }
        } else {
            false
        }
    }

    /// Check if the bank for the given address is available for the given master.
    /// Returns true if non-SRAM, bank is free, or owned by the same master.
    /// Does NOT record ownership.
    pub fn is_available(&self, address: u32, master: &MasterId) -> bool {
        if let Some(bank) = Self::bank_index(address) {
            match self.owners[bank as usize] {
                None => true,
                Some(ref owner) => owner == master,
            }
        } else {
            true
        }
    }

    /// Cumulative contention count.
    pub fn contention_count(&self) -> u64 {
        self.contention_count
    }

    /// Check if the given master was stalled (lost contention) this tick.
    pub fn is_stalled(&self, master: &MasterId) -> bool {
        self.stalled_masters[Self::master_index(master)]
    }

    /// Returns true if any SRAM bank has been claimed this tick.
    /// Must be called before CPU1 execution — when false, contention
    /// is impossible (no prior master wrote to SRAM this tick).
    #[inline]
    pub fn has_prior_sram_owner(&self) -> bool {
        self.owners.iter().any(|o| o.is_some())
    }

    /// Clear per-master stall flags.
    pub fn clear_stalled(&mut self) {
        self.stalled_masters = [false; 3];
    }

    /// Save a snapshot of the current bank ownership state.
    pub fn snapshot_owners(&self) -> [Option<MasterId>; 6] {
        self.owners
    }

    /// Restore bank ownership state from a snapshot.
    pub fn restore_owners(&mut self, snapshot: [Option<MasterId>; 6]) {
        self.owners = snapshot;
        // Conservatively mark dirty: the snapshot may contain owners.
        self.dirty = true;
    }

    /// Convert MasterId to array index.
    fn master_index(master: &MasterId) -> usize {
        match master {
            MasterId::Cpu0 => 0,
            MasterId::Cpu1 => 1,
            MasterId::Dma => 2,
        }
    }

    /// Mark the given master as stalled.
    fn mark_stalled(&mut self, master: &MasterId) {
        self.stalled_masters[Self::master_index(master)] = true;
    }

    /// Compute SRAM bank index from address.
    ///
    /// Returns None for non-SRAM addresses.
    /// - Striped region (0x20000000–0x2003FFFF): bank = (word_offset) % 4
    /// - SRAM4 (0x20040000–0x20040FFF): bank 4
    /// - SRAM5 (0x20041000–0x20041FFF): bank 5
    pub fn bank_index(address: u32) -> Option<u8> {
        if (0x20000000..0x20040000).contains(&address) {
            // Striped: bank = (word_offset) % 4
            let word_offset = (address - 0x20000000) / 4;
            Some((word_offset % 4) as u8)
        } else if (0x20040000..0x20041000).contains(&address) {
            Some(4) // SRAM4
        } else if (0x20041000..0x20042000).contains(&address) {
            Some(5) // SRAM5
        } else {
            None
        }
    }
}

/// ArbitratedBus wraps SimpleBus with SRAM bank contention tracking and stalling.
///
/// Tracks per-tick bank ownership across masters. When contention is detected,
/// the incoming master is marked as stalled. Provides snapshot/restore for
/// bank state to support rollback of contending accesses.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct ArbitratedBus {
    // Cache: the mapped flash contents define the lifetime of DMA constants.
    #[serde(skip)]
    traces: mimop_rp_common::dma::trace::Cache,
    inner: SimpleBus,
    parked_flash: Option<FlatMemory>,
    tracker: BankTracker,
    // Cache: no SRAM line is marked as decoded after both core caches are cold.
    #[serde(skip)]
    code_lines: CodeLineMap,
    // Derived from cache invalidation (bit 0), core 0 MPU enable and nPRIV
    // (bits 1–2), and core 1 MPU enable and nPRIV (bits 3–4), and an outstanding XIP transfer (bit 5).
    #[serde(with = "dirty_bit", rename = "code_dirty")]
    attention: u8,
    // Only meaningful while bit 0 is set. Cold caches need no invalidation.
    #[serde(skip)]
    stale: StaleCode,
    /// When false, SRAM write suppression is bypassed (all writes proceed).
    /// Reserved for tooling that needs to force writes through (e.g. firmware
    /// loaders that share the bus accessor). The emulator stopped using this for
    /// exception entry; stacking now participates in bank contention with a
    /// pre-check + defer policy (see `system.rs::enter_pending_exception`).
    contention_enabled: bool,
}

// Keep the legacy bool in place without recording cache history.
// Protection bits are rebuilt from the CPU and SCS.
mod dirty_bit {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(_: &u8, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bool(false)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
        bool::deserialize(d).map(|_| 0)
    }
}

impl Default for ArbitratedBus {
    fn default() -> Self {
        Self::new()
    }
}

impl ArbitratedBus {
    pub(crate) fn attention(&self) -> u8 {
        self.attention
    }
    pub(crate) fn set_xip_wait(&mut self, waiting: bool) {
        self.attention = (self.attention & !32) | (u8::from(waiting) << 5);
    }
    pub(crate) fn protected(&self, core: usize) -> bool {
        self.attention & (6 << (2 * core)) != 0
    }
    pub(crate) fn set_protection(&mut self, bits: u8) {
        self.attention = (self.attention & 33) | bits
    }
    pub(crate) fn set_mpu(&mut self, core: u32, enabled: bool) {
        let mask = 2 << (2 * core);
        self.attention = (self.attention & !mask) | if enabled { mask } else { 0 };
    }

    #[inline]
    pub fn mark_code(&mut self, pc: u32, width: u32) {
        self.code_lines.mark_code(pc, width);
    }

    pub fn clear_code_lines(&mut self) {
        self.code_lines.clear();
    }

    pub(crate) fn unmark_code_lines(&mut self, start: u32, end: u32) {
        self.code_lines.unmark(start, end);
    }

    pub(crate) fn mark_all_stale(&mut self) {
        self.traces = Default::default();
        self.stale = StaleCode::All;
        self.attention |= 1;
    }

    pub(crate) fn mark_xip_line(&mut self, address: u32) {
        let start = address & 0xfffff8;
        let end = start + 8;
        if !self.is_code_dirty() {
            self.stale = StaleCode::Flash { start, end };
            self.attention |= 1;
        } else if let StaleCode::Flash { start: lo, end: hi } = &mut self.stale {
            *lo = start.min(*lo);
            *hi = end.max(*hi);
        } else {
            self.mark_all_stale();
        }
    }

    #[cold]
    fn mark_stale_range(&mut self, address: u32, width: u32) {
        let base = RP2040_MEMORY_MAP.sram_base;
        let offset = address - base;
        let start = base + (offset & !(CODE_LINE_BYTES - 1));
        let limit = offset
            .saturating_add(width)
            .min(RP2040_MEMORY_MAP.sram_size as u32);
        let end = base + limit.next_multiple_of(CODE_LINE_BYTES);
        if !self.is_code_dirty() {
            self.stale = StaleCode::Range { start, end };
            self.attention |= 1;
        } else if let StaleCode::Range { start: lo, end: hi } = &mut self.stale {
            *lo = start.min(*lo);
            *hi = end.max(*hi);
        } else if matches!(self.stale, StaleCode::Flash { .. }) {
            self.mark_all_stale();
        }
    }

    #[inline]
    pub fn take_code_dirty(&mut self) -> Option<StaleCode> {
        if self.is_code_dirty() {
            self.attention &= !1;
            Some(self.stale)
        } else {
            None
        }
    }

    pub fn is_code_dirty(&self) -> bool {
        self.attention & 1 != 0
    }

    pub(crate) fn replay_dma(
        &mut self,
        dma: &mut mimop_rp_common::dma::DmaController,
        waiting: u32,
        limit: u64,
        ch: usize,
    ) -> u64 {
        self.traces.replay(
            dma,
            &mut self.inner,
            waiting,
            limit,
            |addr| self.code_lines.hits(addr, 4),
            ch,
        )
    }

    // RP2040 §2.1, §2.5. With no CPU grant, ownership is empty
    // before and after every beat. Keep normal code invalidation.
    pub(crate) fn sleeping_dma_write(&mut self, dst: u32, size: u32, value: u32) {
        let ram = self.inner.sram_mut();
        let ok = match size {
            1 => ram.write8(dst, value as u8),
            2 => ram.write16(dst, value as u16),
            _ => ram.write32(dst, value),
        };
        assert!(ok, "validated SRAM write");
        if self.code_lines.hits(dst, size) {
            self.mark_stale_range(dst, size);
        }
    }

    // Forward overlap can feed an earlier write back into a later read.
    // Leave it and any code-line hits to the individual grants.
    pub(crate) fn sleeping_dma_copy(&mut self, src: u32, dst: u32, len: u32) -> bool {
        let ram = self.inner.sram_mut();
        let from = src.wrapping_sub(ram.base()) as usize;
        let to = dst.wrapping_sub(ram.base()) as usize;
        let n = len as usize;
        if from > ram.size().saturating_sub(n)
            || to > ram.size().saturating_sub(n)
            || n > ram.size()
            || (from < to && to < from + n)
            || (dst <= self.code_lines.highest && self.code_lines.hits(dst, len))
        {
            return false;
        }
        ram.as_mut_slice().copy_within(from..from + n, to);
        true
    }

    pub fn dma_write_hits_code(&self, address: u32, width: u32) -> bool {
        self.code_lines.hits(address, width)
    }

    pub fn is_memory_access(&self, address: u32, width: u32, is_write: bool) -> bool {
        self.inner.is_memory_access(address, width, is_write)
    }

    pub fn new() -> Self {
        Self {
            traces: Default::default(),
            inner: SimpleBus::with_map(&RP2040_MEMORY_MAP),
            parked_flash: None,
            tracker: BankTracker::default(),
            code_lines: CodeLineMap::default(),
            attention: 0,
            stale: StaleCode::All,
            contention_enabled: true,
        }
    }

    pub(crate) fn contention_enabled(&self) -> bool {
        self.contention_enabled
    }

    /// Enable or disable SRAM write contention suppression.
    /// When disabled, all writes proceed without bank checking.
    /// Single-master windows restore this before exception stacking.
    pub fn set_contention_enabled(&mut self, enabled: bool) {
        self.contention_enabled = enabled;
    }

    /// Pre-check whether the 8-word exception stack frame (R0-R3, R12, LR,
    /// return PC, xPSR) starting at `new_sp` can be written by `master`
    /// without contention. Returns true when all 8 words' banks are free or
    /// already owned by `master`. Does NOT record ownership — the caller
    /// invokes `exception_entry` next, whose writes record ownership through
    /// the normal `check_sram_write` path.
    ///
    /// Used by the post-step settle phase to defer one core's exception
    /// entry to the next tick when both cores would stack on conflicting
    /// banks.
    pub fn exception_stack_available(&self, new_sp: u32, master: &MasterId) -> bool {
        // Cortex-M0+ exception entry requires a word-aligned SP. A non-aligned
        // SP would silently pass this pre-check today but cause a HardFault
        // (UNALIGNED) on the subsequent stack write. Catch the bug here in
        // debug builds; release builds keep the cheap loop.
        debug_assert_eq!(
            new_sp & 0x3,
            0,
            "exception_stack_available: new_sp {:#010x} is not word-aligned",
            new_sp
        );
        if !self.tracker.dirty {
            return true;
        }
        // Stack frame layout: SP+0..SP+28 in 4-byte words (8 words total).
        for word in 0..8u32 {
            let addr = new_sp.wrapping_add(word * 4);
            if !self.tracker.is_available(addr, master) {
                return false;
            }
        }
        true
    }

    /// Reset bank ownership for a new tick.
    pub fn reset_banks(&mut self) {
        self.tracker.reset();
    }

    /// Get the cumulative contention count.
    pub fn contention_count(&self) -> u64 {
        self.tracker.contention_count()
    }

    pub(crate) fn dma_blocked(&self, src: u32, dst: u32) -> bool {
        self.tracker.dirty
            && (!self.is_bank_available(src, &MasterId::Dma)
                || !self.is_bank_available(dst, &MasterId::Dma))
    }

    /// Check if the bank for the given address is available for the given master.
    /// Returns true if non-SRAM, bank is free, or owned by the same master.
    /// Does NOT record ownership.
    pub fn is_bank_available(&self, address: u32, master: &MasterId) -> bool {
        self.tracker.is_available(address, master)
    }

    /// Check if the given master was stalled (lost contention) this tick.
    pub fn was_stalled(&self, master: &MasterId) -> bool {
        self.tracker.is_stalled(master)
    }

    /// Returns true if any SRAM bank has been claimed this tick.
    /// Must be called before CPU1 execution — when false, contention
    /// is impossible (no prior master wrote to SRAM this tick).
    #[inline]
    pub fn has_prior_sram_owner(&self) -> bool {
        self.tracker.has_prior_sram_owner()
    }

    /// Clear per-master stall flags. Called before each master's step.
    pub fn clear_stalled_master(&mut self) {
        self.tracker.clear_stalled();
    }

    /// Save a snapshot of the current bank ownership state.
    pub fn snapshot_bank_state(&self) -> [Option<MasterId>; 6] {
        self.tracker.snapshot_owners()
    }

    /// Restore bank ownership state from a snapshot.
    pub fn restore_bank_state(&mut self, snapshot: [Option<MasterId>; 6]) {
        self.tracker.restore_owners(snapshot);
    }

    // --- Delegate memory region accessors to inner SimpleBus ---

    /// The underlying memory-region bus (rp-common). Used by the shared
    /// ELF loader; peripheral routing stays in SystemBus.
    pub fn memory_mut(&mut self) -> &mut SimpleBus {
        debug_assert!(
            self.parked_flash.is_none(),
            "memory_mut cannot load parked flash"
        );
        self.mark_all_stale();
        &mut self.inner
    }

    pub fn rom(&self) -> &FlatMemory {
        self.inner.rom()
    }

    pub fn rom_mut(&mut self) -> &mut FlatMemory {
        self.mark_all_stale();
        self.inner.rom_mut()
    }

    pub fn xip(&self) -> &FlatMemory {
        self.inner.xip()
    }

    pub fn xip_mut(&mut self) -> &mut FlatMemory {
        debug_assert!(
            self.parked_flash.is_none(),
            "xip_mut cannot load parked flash"
        );
        self.mark_all_stale();
        self.inner.xip_mut()
    }

    /// Flash array bytes remain available while the CPU XIP gate is closed.
    pub fn flash(&self) -> &FlatMemory {
        self.parked_flash
            .as_ref()
            .unwrap_or_else(|| self.inner.xip())
    }

    /// Mutable flash array access for loaders.
    pub fn flash_mut(&mut self) -> FlashMut<'_> {
        FlashMut { bus: self }
    }

    /// SSI access to flash storage does not itself modify array bytes.
    pub(crate) fn flash_storage_mut(&mut self) -> &mut FlatMemory {
        self.parked_flash
            .as_mut()
            .unwrap_or_else(|| self.inner.xip_mut())
    }

    /// Mark decoded XIP instructions stale after an SSI array modification.
    pub(crate) fn mark_flash_modified(&mut self) {
        if self.parked_flash.is_none() {
            self.mark_all_stale();
        }
    }

    /// Emptying the mapped slot makes every XIP alias miss the existing bus
    /// region lookup. The flash model always uses the slot holding the bytes.
    pub fn set_xip_gate(&mut self, ready: bool) {
        if ready == self.parked_flash.is_none() {
            return;
        }
        // Recorded DMA operands rely on the same mapping as decoded instructions.
        self.traces = Default::default();
        if ready {
            *self.inner.xip_mut() = self.parked_flash.take().unwrap();
        } else {
            self.parked_flash = Some(std::mem::replace(
                self.inner.xip_mut(),
                FlatMemory::new(0x1000_0000, 0, true),
            ));
            // No XIP entry can refill while parked. Reopening preserves
            // any pending flush, and restored caches start cold.
            self.mark_all_stale();
        }
    }

    /// Replaces the flash array with one of another size.
    pub(crate) fn resize_flash(&mut self, bytes: usize, value: u8) {
        let mut flash = FlatMemory::new(RP2040_MEMORY_MAP.xip_base, bytes, true);
        flash.as_mut_slice().fill(value);
        *self.flash_mut() = flash;
    }

    /// A closed gate parks the only flash array and leaves an empty XIP slot.
    pub(crate) fn valid_xip_layout(&self) -> bool {
        let map = RP2040_MEMORY_MAP;
        match &self.parked_flash {
            Some(flash) => {
                flash.base() == map.xip_base
                    && valid_flash_size(flash.size())
                    && flash.is_read_only()
                    && self.inner.xip().base() == map.xip_base
                    && self.inner.xip().size() == 0
                    && self.inner.xip().is_read_only()
            }
            None => {
                self.inner.xip().base() == map.xip_base
                    && valid_flash_size(self.inner.xip().size())
                    && self.inner.xip().is_read_only()
            }
        }
    }

    pub fn sram(&self) -> &FlatMemory {
        self.inner.sram()
    }

    pub fn sram_mut(&mut self) -> &mut FlatMemory {
        self.mark_all_stale();
        self.inner.sram_mut()
    }

    /// Pure `&self` view of an ordinary-memory 32-bit read. Returns exactly
    /// what [`Self::read32`] returns for ROM / XIP / SRAM, including alignment
    /// and bounds failures, without touching bank state.
    #[inline]
    pub fn peek_read32(&self, address: u32) -> Option<u32> {
        self.inner.read32_memory(address)
    }

    /// A byte of the XIP window for the host, see [`SimpleBus::peek_xip8`].
    pub fn peek_xip8(&self, address: u32) -> Option<u8> {
        self.inner.peek_xip8(address)
    }

    /// Check SRAM bank ownership before a write. Records ownership and returns
    /// true if the write should proceed. Returns false if contention was detected
    /// (the write is suppressed — the master will be stalled and rolled back).
    ///
    /// Only writes participate in bank contention. Reads (including instruction
    /// fetch) are excluded because our tick-based model with deterministic
    /// execution order (CPU0 → CPU1 → DMA) makes read values consistent by
    /// construction. This also avoids artificial fetch contention that the
    /// decode cache can only partially hide.
    fn check_sram_write(&mut self, address: u32, master: &MasterId) -> bool {
        if !self.contention_enabled {
            return true; // Contention bypassed (settle phase)
        }
        if address >> 28 == 0x2 {
            // record_access returns true when contention is detected.
            // On contention the master is marked stalled; suppress the write.
            return !self.tracker.record_access(address, master);
        }
        true // non-SRAM: always proceed
    }
}

// §2.6.1. ROM accepts and discards writes, including TinyUSB's EP0 store at zero.
impl BusAccessor<MasterId> for ArbitratedBus {
    fn read8(&mut self, ctx: &MasterId, address: u32) -> Result<u8, BusError> {
        self.inner.read8(ctx, address)
    }

    fn read16(&mut self, ctx: &MasterId, address: u32) -> Result<u16, BusError> {
        self.inner.read16(ctx, address)
    }

    fn read32(&mut self, ctx: &MasterId, address: u32) -> Result<u32, BusError> {
        self.inner.read32(ctx, address)
    }

    fn write8(&mut self, ctx: &MasterId, address: u32, value: u8) -> Result<(), BusError> {
        if !self.check_sram_write(address, ctx) {
            return Ok(()); // Contention — write suppressed
        }
        if address < RP2040_MEMORY_MAP.rom_size as u32 {
            return Ok(());
        }
        self.inner.write8(ctx, address, value)?;
        if self.code_lines.hits(address, 1) {
            self.mark_stale_range(address, 1);
        }
        Ok(())
    }

    fn write16(&mut self, ctx: &MasterId, address: u32, value: u16) -> Result<(), BusError> {
        if !self.check_sram_write(address, ctx) {
            return Ok(()); // Contention — write suppressed
        }
        if address <= RP2040_MEMORY_MAP.rom_size as u32 - 2 {
            return Ok(());
        }
        self.inner.write16(ctx, address, value)?;
        if self.code_lines.hits(address, 2) {
            self.mark_stale_range(address, 2);
        }
        Ok(())
    }

    fn write32(&mut self, ctx: &MasterId, address: u32, value: u32) -> Result<(), BusError> {
        if !self.check_sram_write(address, ctx) {
            return Ok(()); // Contention — write suppressed
        }
        if address <= RP2040_MEMORY_MAP.rom_size as u32 - 4 {
            return Ok(());
        }
        self.inner.write32(ctx, address, value)?;
        if self.code_lines.hits(address, 4) {
            self.mark_stale_range(address, 4);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RP2040 §2.6.3.2. A maintenance store invalidates one eight-byte line.
    #[test]
    fn code_line_ranges_match_byte_intersection() {
        let mut lines = CodeLineMap::default();
        let base = RP2040_MEMORY_MAP.sram_base;
        for i in [0, 63, 64, 150] {
            lines.mark_code(base + i * 32, 2);
        }
        for start in 0..4800 {
            for n in [0, 1, 4, 32, 64, 2048, 4096] {
                assert_eq!(
                    lines.hits(base + start, n),
                    n != 0
                        && [0, 63, 64, 150]
                            .iter()
                            .any(|i| start < (i + 1) * 32 && start + n > i * 32)
                );
            }
        }
    }

    #[test]
    fn xip_line_invalidation() {
        let mut bus = ArbitratedBus::new();
        bus.take_code_dirty();
        bus.mark_xip_line(0x1000000c);
        assert_eq!(
            bus.take_code_dirty(),
            Some(StaleCode::Flash { start: 8, end: 16 })
        );
    }

    #[test]
    fn rom_writes_do_not_fault_or_change_contents() {
        let mut bus = ArbitratedBus::new();
        bus.rom_mut().load(0, &0x12345678u32.to_le_bytes());
        bus.write32(&MasterId::Cpu0, 0, 0).unwrap();
        bus.write16(&MasterId::Cpu1, 2, 0).unwrap();
        bus.write8(&MasterId::Dma, 1, 0).unwrap();
        assert_eq!(bus.read32(&MasterId::Cpu0, 0), Ok(0x12345678));
        assert!(bus.write32(&MasterId::Cpu0, 0x4000, 0).is_err());
    }

    #[test]
    fn store_ranges_cover_written_lines() {
        let mut bus = ArbitratedBus::new();
        let base = RP2040_MEMORY_MAP.sram_base;
        let end = base + RP2040_MEMORY_MAP.sram_size as u32;
        bus.mark_code(base, 96);
        bus.mark_code(end - 2, 2);
        let first = Some(StaleCode::Range {
            start: base,
            end: base + 32,
        });
        bus.write8(&MasterId::Cpu0, base + 31, 0).unwrap();
        assert_eq!(bus.take_code_dirty(), first);
        bus.write16(&MasterId::Cpu0, base + 30, 0).unwrap();
        assert_eq!(bus.take_code_dirty(), first);
        bus.write32(&MasterId::Cpu0, base + 28, 0).unwrap();
        assert_eq!(bus.take_code_dirty(), first);
        bus.write32(&MasterId::Cpu0, end - 4, 0).unwrap();
        assert_eq!(
            bus.take_code_dirty(),
            Some(StaleCode::Range {
                start: end - 32,
                end
            })
        );
        for offsets in [[0, 64], [64, 0]] {
            for offset in offsets {
                bus.write8(&MasterId::Cpu0, base + offset, 0).unwrap();
            }
            assert_eq!(
                bus.take_code_dirty(),
                Some(StaleCode::Range {
                    start: base,
                    end: base + 96
                })
            );
        }
        bus.mark_stale_range(end - 1, u32::MAX);
        assert_eq!(
            bus.take_code_dirty(),
            Some(StaleCode::Range {
                start: end - 32,
                end
            })
        );
        bus.mark_stale_range(base + 30, 4);
        assert_eq!(
            bus.take_code_dirty(),
            Some(StaleCode::Range {
                start: base,
                end: base + 64
            })
        );
    }

    #[test]
    fn full_invalidation_dominates_but_restore_starts_clean() {
        let mut bus = ArbitratedBus::new();
        let pc = RP2040_MEMORY_MAP.sram_base;
        bus.mark_code(pc, 2);
        bus.write8(&MasterId::Cpu0, pc, 1).unwrap();
        let mut bytes = postcard::to_allocvec(&bus).unwrap();
        // Legacy snapshots could set code_dirty just before contention_enabled.
        let dirty = bytes.len() - 2;
        assert_eq!(bytes[dirty], 0);
        bytes[dirty] = 1;
        let restored: ArbitratedBus = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(restored.attention(), 0);
        bus.flash_mut().load(0x1000_0000, &[1]);
        assert_eq!(bus.take_code_dirty(), Some(StaleCode::All));
        bus.sram_mut();
        bus.write8(&MasterId::Cpu0, pc, 2).unwrap();
        assert_eq!(bus.take_code_dirty(), Some(StaleCode::All));
    }

    #[test]
    fn unmark_preserves_neighbors_at_word_edges() {
        let mut map = CodeLineMap::default();
        let base = RP2040_MEMORY_MAP.sram_base;
        map.mark_code(base, 128 * 32);
        map.unmark(base + 63 * 32, base + 65 * 32);
        assert_eq!(map.bits[0], u64::MAX >> 1);
        assert_eq!(map.bits[1], u64::MAX - 1);
        map.unmark(base, base + 128 * 32);
        assert_eq!(&map.bits[..2], &[0, 0]);
    }

    #[test]
    fn flash_mut_marks_only_changed_bytes() {
        let mut bus = ArbitratedBus::new();
        let _ = bus.flash_mut();
        assert!(!bus.is_code_dirty());
        bus.flash_mut().load(0x1000_0000, &[0]);
        assert!(!bus.is_code_dirty());
        bus.flash_mut().load(0x1000_0000, &[1]);
        assert!(bus.take_code_dirty().is_some());
    }

    #[test]
    fn small_flash_blocks_compare_only_written_ranges() {
        let mut bus = ArbitratedBus::new();
        for block in 0..1024 {
            bus.flash_mut().load(0x1000_0000 + block * 4, &[0, 0, 0, 0]);
        }
        assert!(!bus.is_code_dirty());
        bus.flash_mut().load(0x1000_0ffc, &[0, 0, 1, 0]);
        assert!(bus.take_code_dirty().is_some());
        bus.flash_mut().load(0x1000_0ffc, &[0, 0, 1, 0]);
        assert!(!bus.is_code_dirty());
    }

    #[test]
    fn code_line_map_marks_all_touched_lines() {
        let mut map = CodeLineMap::default();
        map.mark_code(0x2000_001e, 4);
        assert!(map.hits(0x2000_0000, 1));
        assert!(map.hits(0x2000_0020, 1));
        assert!(!map.hits(0x2000_0040, 4));
        map.clear();
        assert!(!map.hits(0x2000_001e, 4));
        map.mark_code(0x1000_0000, 4);
        assert!(!map.hits(0x2000_0000, 4));
    }

    #[test]
    fn code_dirty_only_on_successful_writes_to_marked_lines() {
        let mut bus = ArbitratedBus::new();
        bus.mark_code(0x2000_0000, 2);
        bus.write32(&MasterId::Cpu0, 0x2000_0020, 1).unwrap();
        assert!(!bus.is_code_dirty());
        bus.write16(&MasterId::Cpu0, 0x2000_0002, 1).unwrap();
        assert!(bus.take_code_dirty().is_some());
        assert!(bus.take_code_dirty().is_none());
        bus.reset_banks();
        bus.write8(&MasterId::Cpu0, 0x2000_0000, 1).unwrap();
        assert!(bus.take_code_dirty().is_some());
        bus.reset_banks();
        bus.write32(&MasterId::Cpu0, 0x2000_0000, 1).unwrap();
        assert!(bus.take_code_dirty().is_some());
        bus.reset_banks();
        bus.write32(&MasterId::Cpu0, 0x2000_0020, 1).unwrap(); // same bank, unmarked line
        bus.write32(&MasterId::Cpu1, 0x2000_0000, 1).unwrap(); // suppressed
        assert!(!bus.is_code_dirty());
    }

    #[test]
    fn raw_mutable_accessors_dirty_code() {
        let mut bus = ArbitratedBus::new();
        let _ = bus.sram_mut();
        assert!(bus.take_code_dirty().is_some());
        let _ = bus.xip_mut();
        assert!(bus.take_code_dirty().is_some());
        let _ = bus.rom_mut();
        assert!(bus.take_code_dirty().is_some());
        let _ = bus.memory_mut();
        assert!(bus.take_code_dirty().is_some());
    }

    // === BankTracker tests ===

    #[test]
    fn bank_index_striped() {
        assert_eq!(BankTracker::bank_index(0x20000000), Some(0)); // word 0 % 4 = 0
        assert_eq!(BankTracker::bank_index(0x20000004), Some(1)); // word 1 % 4 = 1
        assert_eq!(BankTracker::bank_index(0x20000008), Some(2)); // word 2 % 4 = 2
        assert_eq!(BankTracker::bank_index(0x2000000C), Some(3)); // word 3 % 4 = 3
        assert_eq!(BankTracker::bank_index(0x20000010), Some(0)); // word 4 % 4 = 0 (wrap)
    }

    #[test]
    fn bank_index_sram4_sram5() {
        assert_eq!(BankTracker::bank_index(0x20040000), Some(4));
        assert_eq!(BankTracker::bank_index(0x20040FFF), Some(4));
        assert_eq!(BankTracker::bank_index(0x20041000), Some(5));
        assert_eq!(BankTracker::bank_index(0x20041FFF), Some(5));
    }

    #[test]
    fn bank_index_non_sram() {
        assert_eq!(BankTracker::bank_index(0x00000000), None); // ROM
        assert_eq!(BankTracker::bank_index(0x10000000), None); // XIP
        assert_eq!(BankTracker::bank_index(0x40000000), None); // APB
        assert_eq!(BankTracker::bank_index(0xD0000000), None); // SIO
    }

    #[test]
    fn bank_tracker_no_contention() {
        let mut tracker = BankTracker::default();
        assert!(!tracker.record_access(0x20000000, &MasterId::Cpu0)); // bank 0
        assert!(!tracker.record_access(0x20000004, &MasterId::Cpu1)); // bank 1 — different bank
        assert_eq!(tracker.contention_count(), 0);
    }

    #[test]
    fn bank_tracker_same_master_no_contention() {
        let mut tracker = BankTracker::default();
        assert!(!tracker.record_access(0x20000000, &MasterId::Cpu0));
        assert!(!tracker.record_access(0x20000010, &MasterId::Cpu0)); // same bank 0, same master
        assert_eq!(tracker.contention_count(), 0);
    }

    #[test]
    fn bank_tracker_contention_detected() {
        let mut tracker = BankTracker::default();
        assert!(!tracker.record_access(0x20000000, &MasterId::Cpu0)); // bank 0
        assert!(tracker.record_access(0x20000010, &MasterId::Cpu1)); // bank 0, different master
        assert_eq!(tracker.contention_count(), 1);
    }

    #[test]
    fn bank_tracker_reset_clears_ownership() {
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        tracker.reset();
        // After reset, same bank should be free for different master
        assert!(!tracker.record_access(0x20000000, &MasterId::Cpu1));
        assert_eq!(tracker.contention_count(), 0);
    }

    // === Optimization invariant: dirty-tracked reset ===
    // reset() may skip clearing when no mutation occurred since the last
    // reset. These tests pin the invariant "clean tracker behaves like a
    // freshly cleared one" across every mutation path.

    #[test]
    fn reset_idempotent_when_clean() {
        let mut tracker = BankTracker::default();
        tracker.reset();
        tracker.reset(); // double reset on a clean tracker must be harmless
        assert!(!tracker.has_prior_sram_owner());
        assert!(!tracker.record_access(0x20000000, &MasterId::Cpu0));
        assert!(!tracker.is_stalled(&MasterId::Cpu0));
    }

    #[test]
    fn repeated_record_reset_cycles_stay_clean() {
        // Verifies the dirty flag re-arms after every reset: each cycle the
        // tracker must fully forget the previous tick's ownership.
        let mut tracker = BankTracker::default();
        for _ in 0..3 {
            assert!(!tracker.record_access(0x20000000, &MasterId::Cpu0));
            assert!(tracker.record_access(0x20000010, &MasterId::Cpu1)); // contention
            assert!(tracker.is_stalled(&MasterId::Cpu1));
            tracker.reset();
            assert!(!tracker.has_prior_sram_owner());
            assert!(!tracker.is_stalled(&MasterId::Cpu1));
            // Bank 0 must be free again for the other master
            assert!(!tracker.record_access(0x20000000, &MasterId::Cpu1));
            tracker.reset();
        }
    }

    #[test]
    fn reset_after_restore_owners_clears_state() {
        // restore_owners mutates ownership without going through
        // record_access — reset must still clear it.
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        let snapshot = tracker.snapshot_owners();
        tracker.reset();

        tracker.restore_owners(snapshot);
        assert!(tracker.has_prior_sram_owner());
        tracker.reset();
        assert!(!tracker.has_prior_sram_owner());
        assert!(!tracker.record_access(0x20000000, &MasterId::Cpu1));
    }

    #[test]
    fn reset_after_clear_stalled_clears_ownership() {
        // clear_stalled wipes stall flags but not ownership — a following
        // reset must still clear the owners.
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        tracker.record_access(0x20000010, &MasterId::Cpu1); // contention
        tracker.clear_stalled();
        assert!(!tracker.is_stalled(&MasterId::Cpu1));
        tracker.reset();
        assert!(!tracker.has_prior_sram_owner());
        assert!(!tracker.record_access(0x20000000, &MasterId::Cpu1));
    }

    // === ArbitratedBus tests ===

    #[test]
    fn arbitrated_bus_delegates_sram() {
        let mut bus = ArbitratedBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 0xDEADBEEF)
            .unwrap();
        assert_eq!(bus.read32(&MasterId::Cpu0, 0x20000000).unwrap(), 0xDEADBEEF);
    }

    #[test]
    fn arbitrated_bus_tracks_write_contention() {
        let mut bus = ArbitratedBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 42).unwrap(); // bank 0, write
        bus.write32(&MasterId::Cpu1, 0x20000010, 99).unwrap(); // bank 0, contended — write suppressed
        assert_eq!(bus.contention_count(), 1);
        // Contended write was suppressed: SRAM should still be 0
        assert_eq!(bus.sram().read32(0x20000010), Some(0));
        // Winner's write should be visible
        assert_eq!(bus.sram().read32(0x20000000), Some(42));
    }

    #[test]
    fn peek_read32_matches_read32() {
        let mut bus = ArbitratedBus::new();
        bus.rom_mut()
            .load(0x0000_0100, &0x1122_3344u32.to_le_bytes());
        bus.xip_mut()
            .load(0x1000_0100, &0x5566_7788u32.to_le_bytes());
        bus.write32(&MasterId::Cpu0, 0x2000_0100, 0x99AA_BBCC)
            .unwrap();
        for address in [
            0x0000_0100,                   // ROM
            0x1000_0100,                   // XIP
            0x2000_0100,                   // SRAM
            0x0000_0101,                   // misaligned ROM
            0x1000_0102,                   // misaligned XIP
            0x2000_0103,                   // misaligned SRAM
            0x0000_4000,                   // just past ROM
            0x1000_0000 + 2 * 1024 * 1024, // just past XIP
            0x2004_2000,                   // just past SRAM
            0x3000_0000,                   // unmapped nibble
            0x4000_0000,                   // peripheral space
            0xD000_0050,                   // SIO
        ] {
            assert_eq!(
                bus.peek_read32(address),
                bus.read32(&MasterId::Cpu0, address).ok(),
                "{address:#010x}"
            );
        }
    }

    #[test]
    fn arbitrated_bus_read_does_not_track() {
        let mut bus = ArbitratedBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 42).unwrap(); // bank 0, write
        bus.read32(&MasterId::Cpu1, 0x20000010).unwrap(); // bank 0, read — no contention
        assert_eq!(bus.contention_count(), 0);
    }

    #[test]
    fn arbitrated_bus_no_contention_different_banks() {
        let mut bus = ArbitratedBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 42).unwrap(); // bank 0
        bus.write32(&MasterId::Cpu1, 0x20000004, 99).unwrap(); // bank 1
        assert_eq!(bus.contention_count(), 0);
    }

    #[test]
    fn arbitrated_bus_reset_banks() {
        let mut bus = ArbitratedBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 42).unwrap();
        bus.reset_banks();
        // After reset, different master can write to same bank without contention
        bus.write32(&MasterId::Cpu1, 0x20000000, 99).unwrap();
        assert_eq!(bus.contention_count(), 0);
    }

    // === BankTracker enhancements ===

    #[test]
    fn is_available_free_bank() {
        let tracker = BankTracker::default();
        assert!(tracker.is_available(0x20000000, &MasterId::Cpu0));
    }

    #[test]
    fn is_available_same_master() {
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        assert!(tracker.is_available(0x20000010, &MasterId::Cpu0)); // same bank, same master
    }

    #[test]
    fn is_available_different_master() {
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        assert!(!tracker.is_available(0x20000010, &MasterId::Cpu1)); // same bank, different master
    }

    #[test]
    fn is_available_non_sram() {
        let tracker = BankTracker::default();
        assert!(tracker.is_available(0x10000000, &MasterId::Cpu0)); // XIP, not SRAM
        assert!(tracker.is_available(0x40000000, &MasterId::Cpu1)); // APB
    }

    #[test]
    fn snapshot_restore_owners() {
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0); // bank 0
        tracker.record_access(0x20000004, &MasterId::Cpu1); // bank 1
        let snap = tracker.snapshot_owners();

        // Modify ownership
        tracker.reset();
        tracker.record_access(0x20000000, &MasterId::Dma);

        // Restore
        tracker.restore_owners(snap);
        assert!(tracker.is_available(0x20000000, &MasterId::Cpu0));
        assert!(!tracker.is_available(0x20000000, &MasterId::Cpu1));
    }

    #[test]
    fn stalled_master_tracking() {
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        assert!(!tracker.is_stalled(&MasterId::Cpu1));

        tracker.record_access(0x20000010, &MasterId::Cpu1); // contention
        assert!(tracker.is_stalled(&MasterId::Cpu1));
        assert!(!tracker.is_stalled(&MasterId::Cpu0)); // winner not stalled
    }

    #[test]
    fn stalled_master_cleared_on_reset() {
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        tracker.record_access(0x20000010, &MasterId::Cpu1); // contention
        assert!(tracker.is_stalled(&MasterId::Cpu1));

        tracker.reset();
        assert!(!tracker.is_stalled(&MasterId::Cpu1));
    }

    // === has_prior_sram_owner tests ===

    #[test]
    fn has_prior_sram_owner_empty() {
        let tracker = BankTracker::default();
        assert!(!tracker.has_prior_sram_owner());
    }

    #[test]
    fn has_prior_sram_owner_after_access() {
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        assert!(tracker.has_prior_sram_owner());
    }

    #[test]
    fn has_prior_sram_owner_after_reset() {
        let mut tracker = BankTracker::default();
        tracker.record_access(0x20000000, &MasterId::Cpu0);
        tracker.reset();
        assert!(!tracker.has_prior_sram_owner());
    }

    #[test]
    fn has_prior_sram_owner_non_sram() {
        let mut tracker = BankTracker::default();
        // XIP address should NOT create bank ownership
        tracker.record_access(0x10000000, &MasterId::Cpu0);
        assert!(!tracker.has_prior_sram_owner());
    }

    #[test]
    fn arbitrated_bus_has_prior_sram_owner() {
        let mut bus = ArbitratedBus::new();
        assert!(!bus.has_prior_sram_owner());
        bus.write32(&MasterId::Cpu0, 0x20000000, 42).unwrap();
        assert!(bus.has_prior_sram_owner());
        bus.reset_banks();
        assert!(!bus.has_prior_sram_owner());
    }
}
