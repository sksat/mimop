use mimop_core::{
    assert_dsl::MemWidth, board::Board as BoardTrait, board_io::BoardInput, state::SaveState,
    time::Tick,
};
use mimop_nucleo_g071rb::NucleoG071rb as Board;
use mimop_testkit::firmware::build_m0plus_asm;
fn boot() -> Option<Board> {
    let e = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "adc_scan_trgo")?;
    let mut b = Board::new();
    for (c, v) in [(0, 0.825), (1, 1.65), (2, 2.475)] {
        b.set_adc_voltage(c, v).unwrap();
    }
    b.load_elf(&e).unwrap();
    Some(b)
}
fn buf(b: &Board) -> [u64; 3] {
    [
        b.read_memory(0x20000040, MemWidth::U16).unwrap(),
        b.read_memory(0x20000042, MemWidth::U16).unwrap(),
        b.read_memory(0x20000044, MemWidth::U16).unwrap(),
    ]
}
fn run_checked(b: &mut Board, t: u64) {
    b.run_until(Tick(t));
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
}
#[test]
fn firmware_adc_scan_dma_triggered_by_tim_trgo() {
    let Some(mut b) = boot() else { return };
    assert_eq!(buf(&b), [0, 0, 0]);
    run_checked(&mut b, 10000);
    assert_eq!(buf(&b), [1024, 2048, 3072]);
    let first = buf(&b);
    b.set_adc_voltage(1, 0.4125).unwrap();
    run_checked(&mut b, 12000);
    assert_eq!(buf(&b), [1024, 513, 3072]);
    assert_ne!(first, buf(&b));
}

#[test]
fn firmware_adc_scan_step_run_and_restore_are_equivalent() {
    let Some(mut run) = boot() else { return };
    run_checked(&mut run, 10000);
    run.set_adc_voltage(1, 0.4125).unwrap();
    let saved = run.save_state().unwrap();
    let mut restored = boot().unwrap();
    restored.restore_state(&saved).unwrap();
    run_checked(&mut run, 12000);
    run_checked(&mut restored, 12000);
    assert_eq!(buf(&run), [1024, 513, 3072]);
    assert_eq!(run.save_state().unwrap(), restored.save_state().unwrap());
    let mut stepped = boot().unwrap();
    while stepped.current_tick().0 < 12000 {
        assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
    }
    assert!(!stepped.is_halted(), "{:?}", stepped.halt_reason());
    assert_eq!(buf(&stepped), [1024, 2048, 3072]);
}

use mimop_core::board::BoardDebug as _;
