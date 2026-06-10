//! Property-based tests for bus routing: address mapping, alignment, memory regions.

use proptest::prelude::*;

use essiun_core::bus::BusAccessor;
use essiun_rp2040::bus::{MasterId, RP2040_MEMORY_MAP, SimpleBus};

proptest! {
    #[test]
    fn rom_addresses_readable(offset in 0u32..16384) {
        let mut bus = SimpleBus::with_map(&RP2040_MEMORY_MAP);
        bus.rom_mut().load(offset, &[0x42]);
        let result = bus.read8(&MasterId::Cpu0, offset);
        prop_assert_eq!(result.unwrap(), 0x42);
    }

    #[test]
    fn rom_addresses_not_writable(offset in 0u32..16384) {
        let mut bus = SimpleBus::with_map(&RP2040_MEMORY_MAP);
        let result = bus.write8(&MasterId::Cpu0, offset, 0x42);
        prop_assert!(result.is_err());
    }

    #[test]
    fn sram_roundtrip(offset in 0u32..264*1024-3) {
        let addr = 0x20000000 + (offset & !3); // word-aligned
        let mut bus = SimpleBus::with_map(&RP2040_MEMORY_MAP);
        let val = 0xDEADBEEF_u32;
        bus.write32(&MasterId::Cpu0, addr, val).unwrap();
        let result = bus.read32(&MasterId::Cpu0, addr).unwrap();
        prop_assert_eq!(result, val);
    }

    #[test]
    fn unmapped_addresses_fail(addr in prop::sample::select(vec![
        0x30000000u32, 0x40000000, 0x50000000, 0x80000000, 0xA0000000, 0xC0000000,
    ])) {
        let mut bus = SimpleBus::with_map(&RP2040_MEMORY_MAP);
        let result = bus.read8(&MasterId::Cpu0, addr);
        prop_assert!(result.is_err(), "address 0x{:08X} should be unmapped", addr);
    }

    #[test]
    fn sram_byte_access(offset in 0u32..264*1024, value in any::<u8>()) {
        let addr = 0x20000000 + offset;
        let mut bus = SimpleBus::with_map(&RP2040_MEMORY_MAP);
        bus.write8(&MasterId::Cpu0, addr, value).unwrap();
        let result = bus.read8(&MasterId::Cpu0, addr).unwrap();
        prop_assert_eq!(result, value);
    }

    #[test]
    fn alignment_enforced(offset in 0u32..264*1024) {
        let addr = 0x20000000 + offset;
        let mut bus = SimpleBus::with_map(&RP2040_MEMORY_MAP);
        if addr % 4 != 0 {
            let result = bus.read32(&MasterId::Cpu0, addr);
            prop_assert!(result.is_err(), "unaligned word read at 0x{:08X} should fail", addr);
        }
        if addr % 2 != 0 {
            let result = bus.read16(&MasterId::Cpu0, addr);
            prop_assert!(result.is_err(), "unaligned halfword read at 0x{:08X} should fail", addr);
        }
    }
}
