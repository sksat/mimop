//! Property-based tests for ATmega328P data bus.

use proptest::prelude::*;

use mimop::bus::BusAccessor;
use mimop_atmega328p::bus::{Atmega328pBus, AvrBusCtx};

const CTX: AvrBusCtx = AvrBusCtx;

proptest! {
    /// SRAM: write then read returns same value
    #[test]
    fn sram_roundtrip(offset in 0u32..2048, val in any::<u8>()) {
        let addr = 0x0100 + offset;
        let mut bus = Atmega328pBus::new();
        bus.write8(&CTX, addr, val).unwrap();
        prop_assert_eq!(bus.read8(&CTX, addr).unwrap(), val);
    }

    /// Register file shadow: write then read returns same value
    #[test]
    fn reg_shadow_roundtrip(reg in 0u32..32, val in any::<u8>()) {
        let mut bus = Atmega328pBus::new();
        bus.write8(&CTX, reg, val).unwrap();
        prop_assert_eq!(bus.read8(&CTX, reg).unwrap(), val);
    }

    /// I/O register: write then read returns same value
    /// (skips PINx addresses which have special write-1-to-toggle semantics)
    #[test]
    fn io_roundtrip(offset in 0u32..224, val in any::<u8>()) {
        let addr = 0x20 + offset;
        // PINx addresses are intercepted for toggle; skip them
        if addr == 0x23 || addr == 0x26 || addr == 0x29 {
            return Ok(());
        }
        let mut bus = Atmega328pBus::new();
        bus.write8(&CTX, addr, val).unwrap();
        prop_assert_eq!(bus.read8(&CTX, addr).unwrap(), val);
    }

    /// Addresses beyond SRAM are unmapped
    #[test]
    fn beyond_sram_unmapped(addr in 0x0900u32..0xFFFF) {
        let mut bus = Atmega328pBus::new();
        prop_assert!(bus.read8(&CTX, addr).is_err());
    }

    /// SRAM writes don't affect I/O registers and vice versa
    #[test]
    fn sram_io_isolation(sram_off in 0u32..2048, io_off in 0u32..224, val in any::<u8>()) {
        let sram_addr = 0x0100 + sram_off;
        let io_addr = 0x20 + io_off;
        let mut bus = Atmega328pBus::new();
        let reset = bus.read8(&CTX, io_addr).unwrap();

        bus.write8(&CTX, sram_addr, val).unwrap();
        prop_assert_eq!(bus.read8(&CTX, io_addr).unwrap(), reset, "SRAM write leaked to I/O");

        let mut bus2 = Atmega328pBus::new();
        bus2.write8(&CTX, io_addr, val).unwrap();
        prop_assert_eq!(bus2.read8(&CTX, sram_addr).unwrap(), 0, "I/O write leaked to SRAM");
    }

    /// Dirty tracking: write sets dirty, clear resets it
    #[test]
    fn io_dirty_tracking(offset in 0u32..224, val in any::<u8>()) {
        let addr = 0x20 + offset;
        let mut bus = Atmega328pBus::new();
        bus.clear_dirty();

        prop_assert!(!bus.is_io_dirty(addr));
        bus.write8(&CTX, addr, val).unwrap();
        prop_assert!(bus.is_io_dirty(addr));

        bus.clear_dirty();
        prop_assert!(!bus.is_io_dirty(addr));
    }
}
