use mimop_stm32l476::bus::Stm32l476Bus as Bus;
const BANK: u32 = 0x80000;
use mimop::{bus::BusAccessor, time::Tick};
#[test]
fn pair_and_page() {
    let mut b = Bus::new(true);
    let f = 0x40022000;
    let a = 0x08000000 + BANK;
    for k in [0x45670123, 0xcdef89ab] {
        b.write32(&(), f + 8, k).unwrap();
    }
    b.write32(&(), f + 20, 1).unwrap();
    b.write32(&(), a, 42).unwrap();
    assert_eq!(b.read32(&(), a), Ok(!0));
    b.write32(&(), a + 4, 17).unwrap();
    assert_ne!(b.read32(&(), f + 16).unwrap() & 65536, 0);
    b.set_now(Tick(2000));
    assert_eq!(b.read32(&(), a), Ok(42));
    assert_eq!(b.read32(&(), a + 4), Ok(17));
    b.load_flash((BANK + 2048) as usize, &[0]);
    b.write32(&(), f + 20, 0x10002 | (BANK >> 8)).unwrap();
    b.set_now(Tick(1_000_000));
    assert_eq!(b.read32(&(), a), Ok(!0));
    assert_eq!(b.read8(&(), a + 2048), Ok(0));
}
// RM0444 §3.3 and RM0351 §3.3. A busy bank must stall the same reads after restore.
#[test]
fn pending_word_survives_restore_but_not_reset() {
    use mimop::state::SaveState;
    use mimop_stm32l476::system::Stm32l476System as System;
    let mut s = System::new(true);
    s.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    s.reset().unwrap();
    for k in [0x45670123, 0xcdef89ab] {
        s.cpu_write32(0x40022008, k).unwrap();
    }
    s.cpu_write32(0x40022014, 1).unwrap();
    let a = 0x08000100 + BANK;
    s.cpu_write32(a, 42).unwrap();
    let saved = s.save_state().unwrap();
    s.reset().unwrap();
    s.cpu_write32(a + 4, 17).unwrap();
    s.run_until(Tick(2000));
    assert_eq!(s.peek(a, 4), Some(!0));
    s.restore_state(&saved).unwrap();
    s.cpu_write32(a + 4, 17).unwrap();
    s.run_until(Tick(37));
    let mut t = s.fork().unwrap();
    let mut seed = 37u32;
    while s.current_tick() < Tick(2000) {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(s.current_tick().0 + u64::from(seed % 501 + 1));
        while t.current_tick() < end {
            assert!(t.step_one());
        }
        s.run_until(end);
        assert!(s.save_state().unwrap() == t.save_state().unwrap());
    }
    assert_eq!(s.peek(a, 4), Some(42));
}

// RM0444 and RM0351 §§3.5, 3.7, option programming, loading and WRP.
#[test]
fn option_reload_protects_only_selected_pages() {
    use mimop_stm32l476::system::Stm32l476System as System;
    let mut s = System::new(true);
    s.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    s.reset().unwrap();
    let f = 0x40022000;
    for k in [0x45670123, 0xcdef89ab] {
        s.cpu_write32(f + 8, k).unwrap();
    }
    for k in [0x08192a3b, 0x4c5d6e7f] {
        s.cpu_write32(f + 12, k).unwrap();
    }
    assert_eq!(s.cpu_read32(f + 20).unwrap() >> 30, 0);
    // RM0351 §3.7.8. SRAM2_RST leaves SRAM1 intact.
    s.cpu_write32(0x10000000, 17).unwrap();
    s.cpu_write32(0x20000000, 23).unwrap();
    let options = s.cpu_read32(f + 32).unwrap();
    s.cpu_write32(f + 32, options & !(1 << 25)).unwrap();
    s.cpu_write32(f + 44, 0x10001).unwrap();
    s.cpu_write32(f + 20, 1 << 17).unwrap();
    assert_ne!(s.cpu_read32(f + 16).unwrap() & 65536, 0);
    s.run_until(Tick(500000));
    s.cpu_write32(f + 20, 1 << 27).unwrap();
    s.run_until(Tick(500010));
    assert_eq!(s.cpu_read32(0x10000000), Ok(0));
    assert_eq!(s.cpu_read32(0x20000000), Ok(23));
    assert_eq!(s.cpu_read32(f + 20).unwrap() >> 30, 3);
    for k in [0x45670123, 0xcdef89ab] {
        s.cpu_write32(f + 8, k).unwrap();
    }
    s.cpu_write32(f + 20, 0x1000a).unwrap();
    assert_ne!(s.cpu_read32(f + 16).unwrap() & 16, 0);
    s.cpu_write32(f + 16, 0xffff).unwrap();
    s.cpu_write32(f + 20, 0x10012).unwrap();
    assert_ne!(s.cpu_read32(f + 16).unwrap() & 65536, 0);
}

// RM0444 §3.3.8 and RM0351 §3.3.7, fast programming sequence and MISSERR.
#[test]
fn row_requires_erase_and_64_ordered_stores() {
    let mut b = Bus::new(true);
    let f = 0x40022000;
    let a = 0x08000000;
    b.write32(&(), 0x40021000, 0x79).unwrap();
    for k in [0x45670123, 0xcdef89ab] {
        b.write32(&(), f + 8, k).unwrap();
    }
    b.write32(&(), f + 20, 1 << 18).unwrap();
    b.write32(&(), a, 0).unwrap();
    assert_ne!(b.read32(&(), f + 16).unwrap() & 128, 0);
    b.write32(&(), f + 16, 0xffff).unwrap();
    b.write32(&(), f + 20, 0x10004).unwrap();
    b.set_now(Tick(500000));
    b.write32(&(), f + 20, 1 << 18).unwrap();
    for i in 0..64 {
        b.write32(&(), a + i * 4, i).unwrap();
    }
    assert_ne!(b.read32(&(), f + 16).unwrap() & 65536, 0);
    // DS12232 §5.3.10 and DS10198 §6.3.10, typical fast row time.
    b.set_now(Tick(500000 + 15280 - 1));
    assert_ne!(b.read32(&(), f + 16).unwrap() & 65536, 0);
    b.set_now(Tick(500000 + 15280));
    assert_eq!(b.read32(&(), f + 16).unwrap() & 65536, 0);
    b.set_now(Tick(540000));
    assert_eq!(b.read32(&(), a + 252), Ok(63));
    b.write32(&(), a + 256, 0).unwrap();
    b.write32(&(), a + 260, 0).unwrap();
    b.write32(&(), a + 264, 1).unwrap();
    b.set_now(Tick(541000));
    assert_eq!(b.read32(&(), f + 16).unwrap() & 0x300, 0x300);
    assert_eq!(b.read32(&(), a + 260), Ok(0));
    assert_eq!(b.read32(&(), a + 264), Ok(!0));
}

// RM0444 §3.3.3 and RM0351 §3.7. ECC flags latch the first failing cell.
#[test]
fn ecc_address_clear_and_nmi() {
    use mimop_stm32l476::system::Stm32l476System as System;
    let mut s = System::new(true);
    s.bus_mut().load_flash(
        0,
        &[
            0, 16, 0, 32, 13, 0, 0, 8, 17, 0, 0, 8, 254, 231, 0, 0, 254, 231,
        ],
    );
    s.reset().unwrap();
    let f = 0x40022018;
    s.cpu_write32(f, 1 << 24).unwrap();
    assert!(s.inject_flash_ecc(0x08000010 + BANK, false));
    assert_eq!(s.cpu_read32(f).unwrap(), 0x41000010 + BANK);
    s.cpu_write32(f, 1 << 30).unwrap();
    assert!(s.inject_flash_ecc(0x08000008, true));
    assert_eq!(s.cpu_read32(f).unwrap(), 0x80000008);
    s.run_until(Tick(4));
    assert_eq!(s.cpu().pc(), 0x08000010);
}

// RM0351 §2.6 and SYSCFG_MEMRMP.FB_MODE. BKER still selects the physical bank.
#[test]
fn remap_swaps_aliases_but_preserves_erase_selection() {
    let mut b = Bus::new(true);
    b.load_flash(0, &[1]);
    b.load_flash(0x80000, &[2]);
    b.write32(&(), 0x40021060, 1).unwrap();
    b.write32(&(), 0x40010000, 256).unwrap();
    assert_eq!(b.read8(&(), 0), Ok(2));
    assert_eq!(b.read8(&(), 0x08080000), Ok(1));
    for k in [0x45670123, 0xcdef89ab] {
        b.write32(&(), 0x40022008, k).unwrap();
    }
    b.write32(&(), 0x40022014, 0x10802).unwrap();
    b.set_now(Tick(100000));
    assert_eq!(b.read8(&(), 0x08000000), Ok(255));
    assert_eq!(b.read8(&(), 0x80000), Ok(1));
}

// RM0351 §§3.7.7, 9.2.8, 30.3.16. A corrected error does not assert system break.
#[test]
fn flash_break_holds_moe_until_eccd_clear() {
    use mimop::state::SaveState;
    use mimop_stm32l476::system::Stm32l476System as System;
    let mut s = System::new(true);
    s.cpu_write32(0x40021060, 0x801).unwrap();
    s.cpu_write32(0x4001001c, 8).unwrap();
    s.cpu_write32(0x40012c44, 0x9000).unwrap();
    assert!(s.inject_flash_ecc(0x08000008, false));
    assert_eq!(s.cpu_read32(0x40012c44), Ok(0x9000));
    s.cpu_write32(0x40022018, 1 << 30).unwrap();
    assert!(s.inject_flash_ecc(0x08000008, true));
    assert_eq!(s.cpu_read32(0x40012c44), Ok(0x1000));
    let mut restored = System::new(true);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    restored.cpu_write32(0x40012c44, 0x9000).unwrap();
    assert_eq!(restored.cpu_read32(0x40012c44), Ok(0x1000));
    restored.cpu_write32(0x40022018, 1 << 31).unwrap();
    restored.cpu_write32(0x40012c44, 0x9000).unwrap();
    assert_eq!(restored.cpu_read32(0x40012c44), Ok(0x9000));
}
