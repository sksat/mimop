use essiun_core::state::SaveState;
use essiun_core::time::Tick;
use essiun_stm32f411::system::Stm32f411System;

fn loop_in_sram() -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    sys.bus_mut().load_sram(0, &[0x01, 0x20, 0xfd, 0xe7]);
    sys.cpu_mut().set_pc(0x2000_0000);
    sys.cpu_mut().set_sp_main(0x2002_0000);
    sys
}

#[test]
fn injected_instruction_matches_step_batch_and_restore() {
    let mut step = loop_in_sram();
    assert!(step.step_one());
    assert!(step.step_one());
    assert_eq!(step.cpu().r[0], 1);
    step.inject_sram_xor(0x2000_0000, 2).unwrap();
    let bytes = step.save_state().unwrap();
    let mut batch = Stm32f411System::new(None);
    batch.restore_state(&bytes).unwrap();
    for _ in 0..4 {
        assert!(step.step_one());
    }
    batch.run_until(step.current_tick());
    assert_eq!(step.cpu().r[0], 3);
    assert_eq!(step.save_state().unwrap(), batch.save_state().unwrap());
    assert!(step.current_tick() >= Tick(4));
}

#[test]
fn injected_data_is_visible_to_next_load() {
    let mut sys = Stm32f411System::new(None);
    sys.bus_mut().load_sram(0, &[0x08, 0x68, 0xfd, 0xe7]);
    sys.cpu_mut().set_pc(0x2000_0000);
    sys.cpu_mut().set_sp_main(0x2002_0000);
    sys.cpu_mut().r[1] = 0x2000_0100;
    assert!(sys.step_one());
    assert!(sys.step_one());
    sys.inject_sram_xor(0x2000_0100, 0x55).unwrap();
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 0x55);
}

#[test]
fn reg_xor_is_seen_by_next_instruction_and_flash_xor_changes_cached_code() {
    let mut sys = Stm32f411System::new(None);
    sys.bus_mut().load_sram(0, &[0x01, 0x30]);
    sys.cpu_mut().set_pc(0x2000_0000);
    sys.cpu_mut().r[0] = 5;
    sys.inject_reg_xor(0, "r0", 1).unwrap();
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 5);
    assert!(sys.inject_reg_xor(0, "sp", 1).is_err());

    let mut sys = Stm32f411System::new(None);
    sys.bus_mut().load_flash(0x100, &[0x01, 0x20, 0xfd, 0xe7]);
    sys.cpu_mut().set_pc(0x0800_0100);
    for _ in 0..3 {
        assert!(sys.step_one());
    }
    assert_eq!(sys.cpu().r[0], 1);
    sys.inject_flash_xor(0x0800_0100, 2).unwrap();
    assert!(sys.step_one());
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 3);
    let saved = sys.save_state().unwrap();
    sys.bus_mut()
        .load_flash(0, &[0x00, 0x00, 0x02, 0x20, 0x01, 0x01, 0x00, 0x08]);
    sys.reset().unwrap();
    assert_eq!(sys.bus().peek(0x0800_0100, 1), Some(3));
    let mut restored = Stm32f411System::new(None);
    restored.restore_state(&saved).unwrap();
    assert_eq!(restored.bus().peek(0x0800_0100, 1), Some(3));
}
