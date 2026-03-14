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
}
