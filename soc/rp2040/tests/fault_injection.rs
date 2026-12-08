use essiun_core::state::SaveState;
use essiun_rp2040::system::Rp2040System;

#[test]
fn register_xor_is_seen_by_next_instruction() {
    let mut sys = Rp2040System::new();
    sys.bus.sram_mut().load(0x2000_0000, &[0x01, 0x30]);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[0] = 5;
    sys.inject_reg_xor(0, "r0", 1).unwrap();
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[0], 5);
    assert!(sys.inject_reg_xor(0, "sp", 1).is_err());
}

#[test]
fn flash_xor_changes_cached_instruction_and_survives_state() {
    let mut sys = Rp2040System::new();
    sys.load_flash_bytes(0x1000_0100, &[0x01, 0x20, 0xfd, 0xe7])
        .unwrap();
    sys.core0.cpu.pc = 0x1000_0100;
    for _ in 0..3 {
        sys.step_one();
    }
    assert_eq!(sys.core0.cpu.r[0], 1);
    sys.inject_flash_xor(0x1000_0100, 2).unwrap();
    sys.step_one();
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[0], 3);
    let saved = sys.save_state().unwrap();
    sys.inject_watchdog_reset();
    assert_eq!(sys.bus.flash().read8(0x1000_0100), Some(3));
    let mut restored = Rp2040System::new();
    restored.restore_state(&saved).unwrap();
    assert_eq!(restored.bus.flash().read8(0x1000_0100), Some(3));
}
