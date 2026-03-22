pub mod memory;
pub mod write_kind;

pub use write_kind::WriteKind;

use essiun_core::bus::{AccessWidth, BusAccessor, BusError};
use memory::FlatMemory;

/// Bus master identifier for RP2040.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterId {
    Cpu0,
    Cpu1,
    Dma,
}

/// RP2040 memory map constants.
#[allow(dead_code)]
mod map {
    pub const ROM_BASE: u32 = 0x00000000;
    pub const ROM_SIZE: usize = 16 * 1024; // 16KB

    pub const XIP_BASE: u32 = 0x10000000;
    pub const XIP_SIZE: usize = 2 * 1024 * 1024; // 2MB

    pub const SRAM_BASE: u32 = 0x20000000;
    pub const SRAM_SIZE: usize = 264 * 1024; // 264KB

    pub const APB_BASE: u32 = 0x40000000;
    pub const APB_END: u32 = 0x50200000;

    pub const SIO_BASE: u32 = 0xD0000000;
    pub const SIO_END: u32 = 0xD0000200;

    pub const PPB_BASE: u32 = 0xE0000000;
    pub const PPB_END: u32 = 0xF0000000;
}

/// SimpleBus: address routing for memory regions.
/// Does NOT own peripherals — just memory and address decode.
/// Peripherals are dispatched via callbacks in Rp2040Bus/System.
pub struct SimpleBus {
    rom: FlatMemory,
    xip: FlatMemory,
    sram: FlatMemory,
}

impl Default for SimpleBus {
    fn default() -> Self {
        Self::new()
    }
}

impl SimpleBus {
    pub fn new() -> Self {
        Self {
            rom: FlatMemory::new(map::ROM_BASE, map::ROM_SIZE, true),
            xip: FlatMemory::new(map::XIP_BASE, map::XIP_SIZE, true),
            sram: FlatMemory::new(map::SRAM_BASE, map::SRAM_SIZE, false),
        }
    }

    pub fn rom(&self) -> &FlatMemory {
        &self.rom
    }

    pub fn rom_mut(&mut self) -> &mut FlatMemory {
        &mut self.rom
    }

    pub fn xip(&self) -> &FlatMemory {
        &self.xip
    }

    pub fn xip_mut(&mut self) -> &mut FlatMemory {
        &mut self.xip
    }

    pub fn sram(&self) -> &FlatMemory {
        &self.sram
    }

    pub fn sram_mut(&mut self) -> &mut FlatMemory {
        &mut self.sram
    }

    fn find_memory(&self, address: u32) -> Option<&FlatMemory> {
        match address >> 28 {
            0x0 => self.rom.contains(address).then_some(&self.rom),
            0x1 => self.xip.contains(address).then_some(&self.xip),
            0x2 => self.sram.contains(address).then_some(&self.sram),
            _ => None,
        }
    }

    fn find_memory_mut(&mut self, address: u32) -> Option<&mut FlatMemory> {
        match address >> 28 {
            0x0 => self.rom.contains(address).then_some(&mut self.rom),
            0x1 => self.xip.contains(address).then_some(&mut self.xip),
            0x2 => self.sram.contains(address).then_some(&mut self.sram),
            _ => None,
        }
    }

    fn check_alignment(address: u32, width: AccessWidth) -> Result<(), BusError> {
        let align = match width {
            AccessWidth::Byte => 1,
            AccessWidth::HalfWord => 2,
            AccessWidth::Word => 4,
        };
        if !address.is_multiple_of(align) {
            Err(BusError::Alignment { address, width })
        } else {
            Ok(())
        }
    }
}

impl BusAccessor<MasterId> for SimpleBus {
    fn read8(&mut self, _ctx: &MasterId, address: u32) -> Result<u8, BusError> {
        self.find_memory(address)
            .and_then(|m| m.read8(address))
            .ok_or(BusError::Unmapped { address })
    }

    fn read16(&mut self, _ctx: &MasterId, address: u32) -> Result<u16, BusError> {
        Self::check_alignment(address, AccessWidth::HalfWord)?;
        self.find_memory(address)
            .and_then(|m| m.read16(address))
            .ok_or(BusError::Unmapped { address })
    }

    fn read32(&mut self, _ctx: &MasterId, address: u32) -> Result<u32, BusError> {
        Self::check_alignment(address, AccessWidth::Word)?;
        self.find_memory(address)
            .and_then(|m| m.read32(address))
            .ok_or(BusError::Unmapped { address })
    }

    fn write8(&mut self, _ctx: &MasterId, address: u32, value: u8) -> Result<(), BusError> {
        match self.find_memory_mut(address) {
            Some(m) if m.is_read_only() => Err(BusError::ReadOnly { address }),
            Some(m) => {
                m.write8(address, value);
                Ok(())
            }
            None => Err(BusError::Unmapped { address }),
        }
    }

    fn write16(&mut self, _ctx: &MasterId, address: u32, value: u16) -> Result<(), BusError> {
        Self::check_alignment(address, AccessWidth::HalfWord)?;
        match self.find_memory_mut(address) {
            Some(m) if m.is_read_only() => Err(BusError::ReadOnly { address }),
            Some(m) => {
                m.write16(address, value);
                Ok(())
            }
            None => Err(BusError::Unmapped { address }),
        }
    }

    fn write32(&mut self, _ctx: &MasterId, address: u32, value: u32) -> Result<(), BusError> {
        Self::check_alignment(address, AccessWidth::Word)?;
        match self.find_memory_mut(address) {
            Some(m) if m.is_read_only() => Err(BusError::ReadOnly { address }),
            Some(m) => {
                m.write32(address, value);
                Ok(())
            }
            None => Err(BusError::Unmapped { address }),
        }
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
/// is marked as stalled and the contention counter is incremented. Phase F-2
/// uses the stall flags and snapshot/restore to implement bus stalling and
/// rollback for contending masters.
#[derive(Debug, Clone, Default)]
pub struct BankTracker {
    /// Per-bank owner for the current tick. None = free.
    owners: [Option<MasterId>; 6],
    /// Cumulative contention event count (for profiling/testing).
    contention_count: u64,
    /// The master that was stalled (lost contention) this tick. Reset in reset().
    /// Indexed by MasterId discriminant: 0=Cpu0, 1=Cpu1, 2=Dma.
    stalled_masters: [bool; 3],
}

impl BankTracker {
    /// Reset all bank ownership and stall flags. Called at the start of each tick.
    pub fn reset(&mut self) {
        self.owners = [None; 6];
        self.stalled_masters = [false; 3];
    }

    /// Record an access to the given address by the given master.
    /// Returns true if contention was detected (another master already owns this bank).
    /// When contention occurs, the incoming master is marked as stalled.
    pub fn record_access(&mut self, address: u32, master: &MasterId) -> bool {
        if let Some(bank) = Self::bank_index(address) {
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
/// bank state to support rollback of contending accesses (Phase F-2).
pub struct ArbitratedBus {
    inner: SimpleBus,
    tracker: BankTracker,
    /// When false, SRAM write suppression is bypassed (all writes proceed).
    /// Used during the post-step settle phase where exception_entry stacking
    /// must not be subject to bank contention (deferred to Phase F-3).
    contention_enabled: bool,
}

impl Default for ArbitratedBus {
    fn default() -> Self {
        Self::new()
    }
}

impl ArbitratedBus {
    pub fn new() -> Self {
        Self {
            inner: SimpleBus::new(),
            tracker: BankTracker::default(),
            contention_enabled: true,
        }
    }

    /// Enable or disable SRAM write contention suppression.
    /// When disabled, all writes proceed without bank checking.
    /// Used to bypass contention during the post-step settle phase
    /// (exception_entry stacking). Phase F-3 will add proper handling.
    pub fn set_contention_enabled(&mut self, enabled: bool) {
        self.contention_enabled = enabled;
    }

    /// Reset bank ownership for a new tick.
    pub fn reset_banks(&mut self) {
        self.tracker.reset();
    }

    /// Get the cumulative contention count.
    pub fn contention_count(&self) -> u64 {
        self.tracker.contention_count()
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

    pub fn rom(&self) -> &FlatMemory {
        self.inner.rom()
    }

    pub fn rom_mut(&mut self) -> &mut FlatMemory {
        self.inner.rom_mut()
    }

    pub fn xip(&self) -> &FlatMemory {
        self.inner.xip()
    }

    pub fn xip_mut(&mut self) -> &mut FlatMemory {
        self.inner.xip_mut()
    }

    pub fn sram(&self) -> &FlatMemory {
        self.inner.sram()
    }

    pub fn sram_mut(&mut self) -> &mut FlatMemory {
        self.inner.sram_mut()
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
        self.inner.write8(ctx, address, value)
    }

    fn write16(&mut self, ctx: &MasterId, address: u32, value: u16) -> Result<(), BusError> {
        if !self.check_sram_write(address, ctx) {
            return Ok(()); // Contention — write suppressed
        }
        self.inner.write16(ctx, address, value)
    }

    fn write32(&mut self, ctx: &MasterId, address: u32, value: u32) -> Result<(), BusError> {
        if !self.check_sram_write(address, ctx) {
            return Ok(()); // Contention — write suppressed
        }
        self.inner.write32(ctx, address, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sram_read_write() {
        let mut bus = SimpleBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 0xDEADBEEF)
            .unwrap();
        assert_eq!(bus.read32(&MasterId::Cpu0, 0x20000000).unwrap(), 0xDEADBEEF);
    }

    #[test]
    fn rom_is_read_only() {
        let mut bus = SimpleBus::new();
        bus.rom_mut().load(0x00000000, &[0x42]);
        assert_eq!(bus.read8(&MasterId::Cpu0, 0x00000000).unwrap(), 0x42);
        assert!(matches!(
            bus.write8(&MasterId::Cpu0, 0x00000000, 0xFF),
            Err(BusError::ReadOnly { .. })
        ));
    }

    #[test]
    fn xip_is_read_only() {
        let mut bus = SimpleBus::new();
        bus.xip_mut().load(0x10000000, &[0x42]);
        assert_eq!(bus.read8(&MasterId::Cpu0, 0x10000000).unwrap(), 0x42);
        assert!(matches!(
            bus.write8(&MasterId::Cpu0, 0x10000000, 0xFF),
            Err(BusError::ReadOnly { .. })
        ));
    }

    #[test]
    fn unmapped_address() {
        let mut bus = SimpleBus::new();
        assert!(matches!(
            bus.read8(&MasterId::Cpu0, 0x30000000),
            Err(BusError::Unmapped { .. })
        ));
    }

    #[test]
    fn alignment_error() {
        let mut bus = SimpleBus::new();
        assert!(matches!(
            bus.read32(&MasterId::Cpu0, 0x20000002),
            Err(BusError::Alignment { .. })
        ));
    }

    #[test]
    fn sram_byte_halfword_word() {
        let mut bus = SimpleBus::new();
        bus.write8(&MasterId::Cpu0, 0x20000100, 0xAB).unwrap();
        assert_eq!(bus.read8(&MasterId::Cpu0, 0x20000100).unwrap(), 0xAB);

        bus.write16(&MasterId::Cpu0, 0x20000200, 0xBEEF).unwrap();
        assert_eq!(bus.read16(&MasterId::Cpu0, 0x20000200).unwrap(), 0xBEEF);
    }

    #[test]
    fn sram_full_range() {
        let mut bus = SimpleBus::new();
        // Write to last word of SRAM (264KB = 0x42000)
        let last_word = 0x20000000 + 0x42000 - 4;
        bus.write32(&MasterId::Cpu0, last_word, 0x12345678).unwrap();
        assert_eq!(bus.read32(&MasterId::Cpu0, last_word).unwrap(), 0x12345678);

        // One past end should fail
        assert!(matches!(
            bus.read8(&MasterId::Cpu0, 0x20000000 + 0x42000),
            Err(BusError::Unmapped { .. })
        ));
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

    // === Phase F-2 Step 1: BankTracker enhancements ===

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
