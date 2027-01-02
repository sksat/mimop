use mimop_stm32g071::bus::Stm32g071Bus as Bus;
const BANK: u32 = 0;
use mimop::{bus::BusAccessor, time::Tick};
#[test]
fn pair_and_page() {
    let mut b = Bus::new(None);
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
    b.set_tick(Tick(2000));
    assert_eq!(b.read32(&(), a), Ok(42));
    assert_eq!(b.read32(&(), a + 4), Ok(17));
    b.load_flash((BANK + 2048) as usize, &[0]);
    b.write32(&(), f + 20, 0x10002 | (BANK >> 8)).unwrap();
    b.set_tick(Tick(1_000_000));
    assert_eq!(b.read32(&(), a), Ok(!0));
    assert_eq!(b.read8(&(), a + 2048), Ok(0));
}
// RM0444 §3.3 and RM0351 §3.3. A busy bank must stall the same reads after restore.
#[test]
fn pending_word_survives_restore_but_not_reset() {
    use mimop::state::SaveState;
    use mimop_stm32g071::system::Stm32g071System as System;
    let mut s = System::new(None);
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
    use mimop_stm32g071::system::Stm32g071System as System;
    let mut s = System::new(None);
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
    s.cpu_write32(f + 44, 0x10001).unwrap();
    s.cpu_write32(f + 20, 1 << 17).unwrap();
    assert_ne!(s.cpu_read32(f + 16).unwrap() & 65536, 0);
    s.run_until(Tick(500000));
    s.cpu_write32(f + 20, 1 << 27).unwrap();
    s.run_until(Tick(500010));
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
    let mut b = Bus::new(None);
    let f = 0x40022000;
    let a = 0x08000000;

    for k in [0x45670123, 0xcdef89ab] {
        b.write32(&(), f + 8, k).unwrap();
    }
    b.write32(&(), f + 20, 1 << 18).unwrap();
    b.write32(&(), a, 0).unwrap();
    assert_ne!(b.read32(&(), f + 16).unwrap() & 128, 0);
    b.write32(&(), f + 16, 0xffff).unwrap();
    b.write32(&(), f + 20, 0x10004).unwrap();
    b.set_tick(Tick(500000));
    b.write32(&(), f + 20, 1 << 18).unwrap();
    for i in 0..64 {
        b.write32(&(), a + i * 4, i).unwrap();
    }
    assert_ne!(b.read32(&(), f + 16).unwrap() & 65536, 0);
    // DS12232 §5.3.10 and DS10198 §6.3.10, typical fast row time.
    b.set_tick(Tick(500000 + 27200 - 1));
    assert_ne!(b.read32(&(), f + 16).unwrap() & 65536, 0);
    b.set_tick(Tick(500000 + 27200));
    assert_eq!(b.read32(&(), f + 16).unwrap() & 65536, 0);
    b.set_tick(Tick(540000));
    assert_eq!(b.read32(&(), a + 252), Ok(63));
    b.write32(&(), a + 256, 0).unwrap();
    b.write32(&(), a + 260, 0).unwrap();
    b.write32(&(), a + 264, 1).unwrap();
    b.set_tick(Tick(541000));
    assert_eq!(b.read32(&(), f + 16).unwrap() & 0x300, 0x300);
    assert_eq!(b.read32(&(), a + 260), Ok(0));
    assert_eq!(b.read32(&(), a + 264), Ok(!0));
}

// RM0444 §3.3.3 and RM0351 §3.7. ECC flags latch the first failing cell.
#[test]
fn ecc_address_clear_and_nmi() {
    use mimop_stm32g071::system::Stm32g071System as System;
    let mut s = System::new(None);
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
    assert_eq!(s.cpu().pc, 0x08000010);
}

// RM0444 §3.5.2. The same address is executable and blocked for data loads.
#[test]
fn code_only_region() {
    use mimop_stm32g071::system::Stm32g071System as System;
    let mut s = System::new(None);
    s.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 7, 32, 254, 231]);
    s.reset().unwrap();
    let f = 0x40022000;
    for k in [0x45670123, 0xcdef89ab] {
        s.cpu_write32(f + 8, k).unwrap();
    }
    for k in [0x08192a3b, 0x4c5d6e7f] {
        s.cpu_write32(f + 12, k).unwrap();
    }
    s.cpu_write32(f + 36, 0).unwrap();
    s.cpu_write32(f + 40, 1).unwrap();
    s.cpu_write32(f + 20, 1 << 17).unwrap();
    s.run_until(Tick(400000));
    s.cpu_write32(f + 20, 1 << 27).unwrap();
    s.run_until(Tick(400010));
    assert_eq!(s.cpu().r[0], 7);
    assert_eq!(s.cpu_read32(8), Ok(0));
    assert_ne!(s.cpu_read32(f + 16).unwrap() & (1 << 14), 0);
}

// RM0444 §2.5 boot configuration table and §3.7.8. A pin reset keeps the loaded selection.
#[test]
fn launch_selects_sram_vectors() {
    use mimop_stm32g071::system::Stm32g071System;
    let mut s = Stm32g071System::new(None);
    s.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    s.reset().unwrap();
    s.bus_mut()
        .load_sram(0, &[0, 16, 0, 32, 9, 0, 0, 32, 254, 231]);
    let f = 0x40022000;
    for (reg, key) in [
        (8, 0x45670123),
        (8, 0xcdef89ab),
        (12, 0x08192a3b),
        (12, 0x4c5d6e7f),
    ] {
        s.cpu_write32(f + reg, key).unwrap();
    }
    let optr = s.cpu_read32(f + 32).unwrap();
    s.cpu_write32(f + 32, (optr & !(7 << 24)) | (1 << 24))
        .unwrap();
    s.cpu_write32(f + 20, 1 << 17).unwrap();
    s.run_until(Tick(500000));
    assert_eq!(s.cpu().pc, 0x08000008);
    s.cpu_write32(f + 20, 1 << 27).unwrap();
    s.run_until(Tick(500010));
    assert_eq!(s.cpu().pc, 0x20000008);
    s.reset().unwrap();
    assert_eq!(s.cpu().pc, 0x20000008);
}

// RM0444 §§3.7.6, 8.1.2, 21.3.16. A corrected error does not assert system break.
#[test]
fn flash_break_holds_moe_until_eccd_clear() {
    use mimop::state::SaveState;
    use mimop_stm32g071::system::Stm32g071System as System;
    let mut s = System::new(None);
    s.cpu_write32(0x40021040, 0x801).unwrap();
    s.cpu_write32(0x40010018, 8).unwrap();
    s.cpu_write32(0x40012c44, 0x9000).unwrap();
    assert!(s.inject_flash_ecc(0x08000008, false));
    assert_eq!(s.cpu_read32(0x40012c44), Ok(0x9000));
    s.cpu_write32(0x40022018, 1 << 30).unwrap();
    assert!(s.inject_flash_ecc(0x08000008, true));
    assert_eq!(s.cpu_read32(0x40012c44), Ok(0x1000));
    let mut restored = System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    restored.cpu_write32(0x40012c44, 0x9000).unwrap();
    assert_eq!(restored.cpu_read32(0x40012c44), Ok(0x1000));
    restored.cpu_write32(0x40022018, 1 << 31).unwrap();
    restored.cpu_write32(0x40012c44, 0x9000).unwrap();
    assert_eq!(restored.cpu_read32(0x40012c44), Ok(0x9000));
}
