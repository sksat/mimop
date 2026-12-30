use mimop_core::{bus::BusAccessor, time::Tick};
use mimop_stm32f411::{
    bus::Stm32f411Bus,
    memory_map::{FLASH_BASE as B, FLASH_INTERFACE_BASE as F},
};

#[test]
fn word_program_sector_and_mass_erase() {
    let mut b = Stm32f411Bus::new(None);
    for k in [0x45670123, 0xcdef89ab] {
        b.write32(&(), F + 4, k).unwrap();
    }
    b.write32(&(), F + 16, 0x201).unwrap();
    b.write16(&(), B, 0).unwrap();
    assert_eq!(b.read32(&(), F + 12), Ok(64));
    b.write32(&(), F + 12, 64).unwrap();
    b.write32(&(), B, 0x1234).unwrap();
    assert_eq!(b.read32(&(), F + 12), Ok(1 << 16));
    b.set_now(Tick(10000));
    assert_eq!(b.read32(&(), 0), Ok(0x1234));
    b.load_flash(16384, &[0]);
    b.write32(&(), F + 16, 0x10002).unwrap();
    b.set_now(Tick(20_000_000));
    assert_eq!(b.read32(&(), B), Ok(!0));
    assert_eq!(b.read8(&(), B + 16384), Ok(0));
    b.write32(&(), F + 16, 0x10004).unwrap();
    b.set_now(Tick(200_000_000));
    assert_eq!(b.read8(&(), B + 16384), Ok(255));
}
#[path = "common/program.rs"]
mod common;
#[test]
fn busy_fetch_split_and_restore() {
    use mimop_core::state::SaveState;
    let mut s = common::program(&[0xe7fe]);
    for k in [0x45670123, 0xcdef89ab] {
        s.cpu_write32(F + 4, k).unwrap();
    }
    s.cpu_write32(F + 16, 0x201).unwrap();
    s.cpu_write32(B + 64, 0).unwrap();
    s.run_until(Tick(50));
    assert_eq!(s.executed_instructions(), 0);
    let bytes = s.save_state().unwrap();
    let mut t = common::program(&[0xe7fe]);
    t.restore_state(&bytes).unwrap();
    for _ in 50..300 {
        t.step_one();
    }
    s.run_until(Tick(300));
    assert_eq!(s.executed_instructions(), 44);
    assert_eq!(s.save_state().unwrap(), t.save_state().unwrap());
}
