use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_core::board::BoardSystem;
use essiun_core::board_io::BoardInput;
use essiun_core::fault::Fault;
use essiun_core::state::SaveState;

#[test]
fn next_lds_observes_sram_flip_after_restore() {
    let mut step = ArduinoUnoSystem::new();
    let program = [0x00, 0x91, 0x00, 0x01, 0xfd, 0xcf];
    step.soc_mut().load_flash(0, &program);
    assert!(BoardSystem::step_one(&mut step));
    assert!(BoardSystem::step_one(&mut step));
    step.inject_fault(&Fault::SramXor {
        addr: 0x100,
        xor: 0x42,
    })
    .unwrap();
    let bytes = step.save_state().unwrap();
    let mut batch = ArduinoUnoSystem::new();
    batch.restore_state(&bytes).unwrap();
    assert!(BoardSystem::step_one(&mut step));
    batch.run_until(step.current_tick());
    assert_eq!(step.soc().cpu.r[16], 0x42);
    assert_eq!(step.save_state().unwrap(), batch.save_state().unwrap());
}
