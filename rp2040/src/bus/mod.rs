pub mod memory;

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

/// SRAM bank contention tracker.
///
/// RP2040 has 6 independent SRAM banks:
/// - SRAM0-3: 4 × 64KB (word-striped at 0x20000000–0x2003FFFF)
/// - SRAM4: 4KB (0x20040000–0x20040FFF)
/// - SRAM5: 4KB (0x20041000–0x20041FFF)
///
/// Tracks per-tick bank ownership. When multiple masters access the same bank
/// in a single tick, contention is detected and counted. In Phase F-1, accesses
/// still succeed (no stalling); the counter provides observability for future
/// Phase F-2 stall implementation.
#[derive(Debug, Clone, Default)]
pub struct BankTracker {
    /// Per-bank owner for the current tick. None = free.
    owners: [Option<MasterId>; 6],
    /// Cumulative contention event count (for profiling/testing).
    contention_count: u64,
}

impl BankTracker {
    /// Reset all bank ownership. Called at the start of each tick.
    pub fn reset(&mut self) {
        self.owners = [None; 6];
    }

    /// Record an access to the given address by the given master.
    /// Returns true if contention was detected (another master already owns this bank).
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
                    true
                }
            }
        } else {
            false
        }
    }

    /// Cumulative contention count.
    pub fn contention_count(&self) -> u64 {
        self.contention_count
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

/// ArbitratedBus wraps SimpleBus with SRAM bank contention tracking.
///
/// In Phase F-1, all accesses succeed (no stalling). Contention is detected
/// and counted for observability. Phase F-2 will add actual stall/rollback.
#[derive(Default)]
pub struct ArbitratedBus {
    inner: SimpleBus,
    tracker: BankTracker,
}

impl ArbitratedBus {
    pub fn new() -> Self {
        Self {
            inner: SimpleBus::new(),
            tracker: BankTracker::default(),
        }
    }

    /// Reset bank ownership for a new tick.
    pub fn reset_banks(&mut self) {
        self.tracker.reset();
    }

    /// Get the cumulative contention count.
    pub fn contention_count(&self) -> u64 {
        self.tracker.contention_count()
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

    /// Record SRAM access for bank tracking (called before delegating to inner).
    fn track_sram(&mut self, address: u32, master: &MasterId) {
        if address >> 28 == 0x2 {
            self.tracker.record_access(address, master);
        }
    }
}

impl BusAccessor<MasterId> for ArbitratedBus {
    fn read8(&mut self, ctx: &MasterId, address: u32) -> Result<u8, BusError> {
        let result = self.inner.read8(ctx, address);
        if result.is_ok() {
            self.track_sram(address, ctx);
        }
        result
    }

    fn read16(&mut self, ctx: &MasterId, address: u32) -> Result<u16, BusError> {
        let result = self.inner.read16(ctx, address);
        if result.is_ok() {
            self.track_sram(address, ctx);
        }
        result
    }

    fn read32(&mut self, ctx: &MasterId, address: u32) -> Result<u32, BusError> {
        let result = self.inner.read32(ctx, address);
        if result.is_ok() {
            self.track_sram(address, ctx);
        }
        result
    }

    fn write8(&mut self, ctx: &MasterId, address: u32, value: u8) -> Result<(), BusError> {
        let result = self.inner.write8(ctx, address, value);
        if result.is_ok() {
            self.track_sram(address, ctx);
        }
        result
    }

    fn write16(&mut self, ctx: &MasterId, address: u32, value: u16) -> Result<(), BusError> {
        let result = self.inner.write16(ctx, address, value);
        if result.is_ok() {
            self.track_sram(address, ctx);
        }
        result
    }

    fn write32(&mut self, ctx: &MasterId, address: u32, value: u32) -> Result<(), BusError> {
        let result = self.inner.write32(ctx, address, value);
        if result.is_ok() {
            self.track_sram(address, ctx);
        }
        result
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
    fn arbitrated_bus_tracks_contention() {
        let mut bus = ArbitratedBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 42).unwrap(); // bank 0
        bus.read32(&MasterId::Cpu1, 0x20000010).unwrap(); // bank 0, different master
        assert_eq!(bus.contention_count(), 1);
    }

    #[test]
    fn arbitrated_bus_no_contention_different_banks() {
        let mut bus = ArbitratedBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 42).unwrap(); // bank 0
        bus.read32(&MasterId::Cpu1, 0x20000004).unwrap(); // bank 1
        assert_eq!(bus.contention_count(), 0);
    }

    #[test]
    fn arbitrated_bus_reset_banks() {
        let mut bus = ArbitratedBus::new();
        bus.write32(&MasterId::Cpu0, 0x20000000, 42).unwrap();
        bus.reset_banks();
        bus.read32(&MasterId::Cpu1, 0x20000000).unwrap();
        assert_eq!(bus.contention_count(), 0);
    }
}
