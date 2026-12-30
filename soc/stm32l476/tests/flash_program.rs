use mimop_stm32l476::bus::Stm32l476Bus as Bus;
const BANK: u32 = 0x80000;
use mimop_core::{bus::BusAccessor, time::Tick};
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
#[test]
fn pending_word_survives_restore_but_not_reset() {
    use mimop_core::state::SaveState;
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
    s.run_until(Tick(2000));
    assert_eq!(s.peek(a, 4), Some(42));
}
