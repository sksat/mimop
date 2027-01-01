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
    s.run_until(Tick(2000));
    assert_eq!(s.peek(a, 4), Some(42));
}

#[test]
fn unsupported_flash_modes_are_named() {
    let mut b = Bus::new(None);
    b.read32(&(), 0x40022018).unwrap();
    assert!(b.take_halt_reason().unwrap().contains("ECCR"));
    for k in [0x45670123, 0xcdef89ab] {
        b.write32(&(), 0x40022008, k).unwrap();
    }
    b.write32(&(), 0x40022014, 1 << 18).unwrap();
    assert!(b.take_halt_reason().unwrap().contains("fast row"));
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
