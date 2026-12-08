use essiun_atmega328p::system::Atmega328pSystem;
use essiun_core::state::SaveState;

#[test]
fn register_xor_is_seen_by_next_instruction() {
    let mut sys = Atmega328pSystem::new();
    sys.load_flash(0, &[0x01, 0x0f]);
    sys.cpu.r[16] = 5;
    sys.cpu.r[17] = 1;
    sys.inject_reg_xor(0, "r16", 1).unwrap();
    sys.step_one();
    assert_eq!(sys.cpu.r[16], 5);
    assert!(sys.inject_reg_xor(0, "r16", 0x100).is_err());
    assert!(sys.inject_reg_xor(0, "pc", 0x4000).is_err());
}

#[test]
fn flash_xor_changes_cached_instruction_and_survives_reset_and_state() {
    let mut sys = Atmega328pSystem::new();
    sys.load_flash(0, &[0x01, 0xe0, 0xfe, 0xcf]);
    for _ in 0..3 {
        sys.step_one();
    }
    assert_eq!(sys.cpu.r[16], 1);
    sys.inject_flash_xor(0, 2).unwrap();
    sys.step_one();
    sys.step_one();
    assert_eq!(sys.cpu.r[16], 3);
    let saved = sys.save_state().unwrap();
    let mut restored = Atmega328pSystem::new();
    restored.restore_state(&saved).unwrap();
    assert_eq!(restored.flash[0], 3);
    sys.wdt_system_reset();
    assert_eq!(sys.flash[0], 3);
}
