//! Memory-region bus shared by RP-family SoCs.

use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, width_bytes};

use crate::memory::FlatMemory;

/// Memory-region geometry for an RP-family SoC.
///
/// Bases are architecturally fixed across the family (ROM at
/// 0x00000000, XIP at 0x10000000, SRAM at 0x20000000 — each in its own
/// 256MB nibble, which [`SimpleBus`]'s dispatch relies on); sizes differ
/// per SoC (RP2040: 16KB/2MB/264KB, RP2350: 32KB/up-to-16MB/520KB).
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct MemoryMap {
    pub rom_base: u32,
    pub rom_size: usize,
    pub xip_base: u32,
    pub xip_size: usize,
    pub sram_base: u32,
    pub sram_size: usize,
}

/// SimpleBus: address routing for memory regions.
/// Does NOT own peripherals — just memory and address decode.
/// Peripherals are dispatched by the SoC's system bus.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SimpleBus {
    /// ROM, XIP and SRAM, indexed by [`SimpleBus::ROM`] / [`SimpleBus::XIP`] /
    /// [`SimpleBus::SRAM`] (also the address nibble `address >> 28`).
    mem: [FlatMemory; 4],
}

const ROM: usize = SimpleBus::ROM;
const XIP: usize = SimpleBus::XIP;
const SRAM: usize = SimpleBus::SRAM;

impl SimpleBus {
    pub const ROM: usize = 0;
    pub const XIP: usize = 1;
    pub const SRAM: usize = 2;
    /// Backing array for clipped fetch windows when direct data reads are gated.
    pub const PARKED: usize = 3;

    pub fn map_xip(&mut self, enabled: bool) {
        if enabled == (self.xip().size() == 0) {
            self.mem.swap(XIP, Self::PARKED);
        }
    }

    pub fn flash_array_mut(&mut self) -> &mut FlatMemory {
        let i = if self.xip().size() == 0 {
            Self::PARKED
        } else {
            XIP
        };
        &mut self.mem[i]
    }

    /// A byte of the XIP window for the host. The flash ignores the address bits above its size.
    pub fn peek_xip8(&self, address: u32) -> Option<u8> {
        let flash = self.xip().as_slice();
        let offset = address.wrapping_sub(self.xip().base());
        (offset < 1 << 24 && !flash.is_empty())
            .then(|| flash.get(offset as usize % flash.len()).copied())
            .flatten()
    }

    /// Build the bus for the given SoC memory geometry.
    pub fn with_map(map: &MemoryMap) -> Self {
        Self {
            mem: [
                FlatMemory::new(map.rom_base, map.rom_size, true),
                FlatMemory::new(map.xip_base, map.xip_size, true),
                FlatMemory::new(map.sram_base, map.sram_size, false),
                FlatMemory::new(map.xip_base, 0, true),
            ],
        }
    }

    /// The memory at `index` ([`Self::ROM`], [`Self::XIP`] or [`Self::SRAM`]).
    /// One indexed load, so a caller that keeps the index (RP2350's fetch
    /// window) selects its memory without a branch.
    #[inline(always)]
    pub fn memory(&self, index: usize) -> &FlatMemory {
        &self.mem[index]
    }

    pub fn rom(&self) -> &FlatMemory {
        &self.mem[ROM]
    }

    pub fn rom_mut(&mut self) -> &mut FlatMemory {
        &mut self.mem[ROM]
    }

    pub fn xip(&self) -> &FlatMemory {
        &self.mem[XIP]
    }

    pub fn xip_mut(&mut self) -> &mut FlatMemory {
        &mut self.mem[XIP]
    }

    pub fn sram(&self) -> &FlatMemory {
        &self.mem[SRAM]
    }

    pub fn sram_mut(&mut self) -> &mut FlatMemory {
        &mut self.mem[SRAM]
    }

    /// Halfword read from ROM / XIP / SRAM without building a
    /// `BusError`: `Some` exactly when [`BusAccessor::read16`] would return
    /// `Ok` (aligned and inside a memory region), with the same value.
    /// Reads of these regions have no side effects, so a caller may use it
    /// as the fast path of a halfword read and fall back to the full
    /// access on `None` (the RP2350 instruction fetch does).
    #[inline(always)]
    pub fn read16_memory(&self, address: u32) -> Option<u16> {
        if address & 1 != 0 {
            return None;
        }
        let mem = match address >> 28 {
            0x0 => &self.mem[ROM],
            0x1 => &self.mem[XIP],
            0x2 => &self.mem[SRAM],
            _ => return None,
        };
        mem.read16(address)
    }

    #[inline(always)]
    pub fn read8_memory(&self, address: u32) -> Option<u8> {
        self.memory_for_address(address)?.read8(address)
    }

    #[inline(always)]
    pub fn write8_memory(&mut self, address: u32, value: u8) -> bool {
        self.mem
            .get_mut((address >> 28) as usize)
            .is_some_and(|m| m.write8(address, value))
    }

    #[inline(always)]
    pub fn write16_memory(&mut self, address: u32, value: u16) -> bool {
        if !address.is_multiple_of(2) {
            return false;
        }
        self.mem
            .get_mut((address >> 28) as usize)
            .is_some_and(|m| m.write_bytes(address, value.to_le_bytes()))
    }

    #[inline(always)]
    pub fn read32_memory(&self, address: u32) -> Option<u32> {
        if !address.is_multiple_of(4) {
            return None;
        }
        self.memory_for_address(address)?
            .read_bytes(address)
            .map(u32::from_le_bytes)
    }

    #[inline(always)]
    pub fn write32_memory(&mut self, address: u32, value: u32) -> bool {
        if !address.is_multiple_of(4) {
            return false;
        }
        self.mem
            .get_mut((address >> 28) as usize)
            .is_some_and(|m| m.write_bytes(address, value.to_le_bytes()))
    }

    /// Select the memory by address nibble. The caller checks its bounds.
    #[inline(always)]
    pub fn memory_for_address(&self, address: u32) -> Option<&FlatMemory> {
        self.mem.get((address >> 28) as usize)
    }

    fn find_memory(&self, address: u32) -> Option<&FlatMemory> {
        match address >> 28 {
            0x0 => self.mem[ROM].contains(address).then_some(&self.mem[ROM]),
            0x1 => self.mem[XIP].contains(address).then_some(&self.mem[XIP]),
            0x2 => self.mem[SRAM].contains(address).then_some(&self.mem[SRAM]),
            _ => None,
        }
    }

    /// Whether a bus access is served entirely by ordinary memory.
    pub fn is_memory_access(&self, address: u32, width: u32, is_write: bool) -> bool {
        if !address.is_multiple_of(width) {
            return false;
        }
        self.find_memory(address).is_some_and(|mem| {
            (!is_write || !mem.is_read_only())
                && address.wrapping_sub(mem.base()) as usize + width as usize <= mem.size()
        })
    }

    fn find_memory_mut(&mut self, address: u32) -> Option<&mut FlatMemory> {
        match address >> 28 {
            0x0 => self.mem[ROM]
                .contains(address)
                .then_some(&mut self.mem[ROM]),
            0x1 => self.mem[XIP]
                .contains(address)
                .then_some(&mut self.mem[XIP]),
            0x2 => self.mem[SRAM]
                .contains(address)
                .then_some(&mut self.mem[SRAM]),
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

/// Generic over the master context: SimpleBus does no arbitration, so it
/// never inspects `ctx` (RP2040 instantiates with its `MasterId`).
impl<Ctx> BusAccessor<Ctx> for SimpleBus {
    fn probe(
        &self,
        _ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if width != AccessWidth::Byte {
            Self::check_alignment(address, width)?;
        }
        let last = address.wrapping_add(width_bytes(width) - 1);
        match self.find_memory(address) {
            Some(m) if m.contains(last) => {
                if kind == BusAccessKind::Write && m.is_read_only() {
                    Err(BusError::ReadOnly { address })
                } else {
                    Ok(())
                }
            }
            _ => Err(BusError::Unmapped { address }),
        }
    }

    fn read8(&mut self, _ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        self.find_memory(address)
            .and_then(|m| m.read8(address))
            .ok_or(BusError::Unmapped { address })
    }

    fn read16(&mut self, _ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        Self::check_alignment(address, AccessWidth::HalfWord)?;
        self.find_memory(address)
            .and_then(|m| m.read16(address))
            .ok_or(BusError::Unmapped { address })
    }

    fn read32(&mut self, _ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        Self::check_alignment(address, AccessWidth::Word)?;
        self.find_memory(address)
            .and_then(|m| m.read32(address))
            .ok_or(BusError::Unmapped { address })
    }

    fn write8(&mut self, _ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        match self.find_memory_mut(address) {
            Some(m) if m.is_read_only() => Err(BusError::ReadOnly { address }),
            Some(m) => {
                m.write8(address, value);
                Ok(())
            }
            None => Err(BusError::Unmapped { address }),
        }
    }

    fn write16(&mut self, _ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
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

    fn write32(&mut self, _ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// RP2040-shaped map for unit tests (ctx = unit).
    const TEST_MAP: MemoryMap = MemoryMap {
        rom_base: 0x0000_0000,
        rom_size: 16 * 1024,
        xip_base: 0x1000_0000,
        xip_size: 2 * 1024 * 1024,
        sram_base: 0x2000_0000,
        sram_size: 264 * 1024,
    };

    #[test]
    fn sram_read_write() {
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        bus.write32(&(), 0x2000_0000, 0xDEAD_BEEF).unwrap();
        assert_eq!(bus.read32(&(), 0x2000_0000).unwrap(), 0xDEAD_BEEF);
    }

    #[test]
    fn rom_is_read_only() {
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        assert!(matches!(
            bus.write32(&(), 0x0000_0000, 1),
            Err(BusError::ReadOnly { .. })
        ));
        assert_eq!(bus.read32(&(), 0x0000_0000).unwrap(), 0);
    }

    #[test]
    fn xip_is_read_only_on_bus() {
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        assert!(matches!(
            bus.write32(&(), 0x1000_0000, 1),
            Err(BusError::ReadOnly { .. })
        ));
    }

    #[test]
    fn unmapped_address() {
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        assert!(matches!(
            bus.read32(&(), 0x6000_0000),
            Err(BusError::Unmapped { .. })
        ));
    }

    #[test]
    fn alignment_error() {
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        assert!(matches!(
            bus.read32(&(), 0x2000_0001),
            Err(BusError::Alignment { .. })
        ));
        assert!(matches!(
            bus.read16(&(), 0x2000_0001),
            Err(BusError::Alignment { .. })
        ));
    }

    #[test]
    fn sram_byte_halfword_word() {
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        bus.write8(&(), 0x2000_0000, 0x11).unwrap();
        bus.write16(&(), 0x2000_0002, 0x2233).unwrap();
        assert_eq!(bus.read8(&(), 0x2000_0000).unwrap(), 0x11);
        assert_eq!(bus.read16(&(), 0x2000_0002).unwrap(), 0x2233);
        assert_eq!(bus.read32(&(), 0x2000_0000).unwrap(), 0x2233_0011);
    }

    /// `probe` predicts the outcome of the real access for every region
    /// edge (ROM / XIP read-only, SRAM end, alignment, unmapped).
    #[test]
    fn probe_agrees_with_access() {
        let sram_end = 0x2000_0000 + TEST_MAP.sram_size as u32;
        let rom_end = TEST_MAP.rom_size as u32;
        let mut addrs = vec![0x6000_0000, 0x1000_0000, 0x2000_0000];
        for edge in [sram_end, rom_end] {
            addrs.extend((edge - 6)..(edge + 3));
        }
        for &a in &addrs {
            for width in [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word] {
                for kind in [BusAccessKind::Read, BusAccessKind::Write] {
                    let mut bus = SimpleBus::with_map(&TEST_MAP);
                    let probed = BusAccessor::<()>::probe(&bus, &(), a, width, kind);
                    let real = match (width, kind) {
                        (AccessWidth::Byte, BusAccessKind::Read) => bus.read8(&(), a).map(|_| ()),
                        (AccessWidth::HalfWord, BusAccessKind::Read) => {
                            bus.read16(&(), a).map(|_| ())
                        }
                        (AccessWidth::Word, BusAccessKind::Read) => bus.read32(&(), a).map(|_| ()),
                        (AccessWidth::Byte, BusAccessKind::Write) => bus.write8(&(), a, 0),
                        (AccessWidth::HalfWord, BusAccessKind::Write) => bus.write16(&(), a, 0),
                        (AccessWidth::Word, BusAccessKind::Write) => bus.write32(&(), a, 0),
                    };
                    assert_eq!(probed, real, "{a:#x} {width:?} {kind:?}");
                }
            }
        }
    }

    #[test]
    fn sram_full_range() {
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        let last = 0x2000_0000 + (TEST_MAP.sram_size as u32) - 4;
        bus.write32(&(), last, 0xCAFE_F00D).unwrap();
        assert_eq!(bus.read32(&(), last).unwrap(), 0xCAFE_F00D);
        assert!(matches!(
            bus.read32(&(), last + 4),
            Err(BusError::Unmapped { .. })
        ));
    }
}
