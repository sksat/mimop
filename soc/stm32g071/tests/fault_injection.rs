use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32g071::system::Stm32g071System;

fn machine() -> Stm32g071System {
    let mut system = Stm32g071System::new(None);
    let mut flash = [0xff; 0x80];
    flash[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0x3001u16.to_le_bytes());
    flash[0x42..0x44].copy_from_slice(&0xe7fdu16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system
}

#[test]
fn flash_fault_invalidates_decoded_instruction_and_survives_restore() {
    let mut batched = machine();
    batched.run_until(Tick(10));
    let before = batched.cpu().r[0];
    batched.inject_flash_xor(0x0800_0040, 1).unwrap();
    let bytes = batched.save_state().unwrap();
    let mut stepped = Stm32g071System::new(None);
    stepped.restore_state(&bytes).unwrap();
    batched.run_until(Tick(30));
    while stepped.current_tick().0 < 30 {
        stepped.step_one();
    }
    assert_eq!(batched.cpu().r[0], before);
    let a = batched.snapshot();
    let b = stepped.snapshot();
    assert_eq!(a.cpu, b.cpu);
    assert_eq!(a.scs, b.scs);
    assert_eq!(a.bus_state, b.bus_state);
    assert_eq!(a.tick, b.tick);
}

#[test]
fn register_and_sram_faults_are_validated() {
    let mut system = machine();
    system.inject_reg_xor(0, "r0", 0x40).unwrap();
    system.inject_sram_xor(0x2000_0010, 0x80).unwrap();
    assert_eq!(system.cpu().r[0], 0x40);
    assert_eq!(system.peek(0x2000_0010, 1), Some(0x80));
    assert!(system.inject_reg_xor(1, "r0", 1).is_err());
    assert!(system.inject_flash_xor(0x0802_0000, 1).is_err());
    assert!(system.inject_sram_xor(0x2000_9000, 1).is_err());
    assert_eq!(
        system.fork().unwrap().save_state().unwrap(),
        system.save_state().unwrap()
    );
}

#[test]
fn sram_fault_invalidates_previously_executed_instruction() {
    let mut system = Stm32g071System::new(None);
    let mut vectors = [0xff; 8];
    vectors[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    vectors[4..8].copy_from_slice(&0x2000_0041u32.to_le_bytes());
    system.bus_mut().load_flash(0, &vectors);
    system.bus_mut().load_sram(0x40, &[0x01, 0x30, 0xfd, 0xe7]);
    system.reset().unwrap();
    system.run_until(Tick(10));
    let before = system.cpu().r[0];
    system.inject_sram_xor(0x2000_0040, 1).unwrap();
    system.run_until(Tick(20));
    assert_eq!(system.cpu().r[0], before);
}
