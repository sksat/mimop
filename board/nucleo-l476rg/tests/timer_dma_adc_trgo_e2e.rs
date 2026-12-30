use mimop_core::{
    assert_dsl::MemWidth, board::Board as BoardTrait, board_io::BoardInput, state::SaveState,
    time::Tick,
};
use mimop_nucleo_l476rg::NucleoL476rg as Board;
use mimop_testkit::firmware::build_l476_asm;

fn boot() -> Option<Board> {
    let elf = build_l476_asm(env!("CARGO_MANIFEST_DIR"), "adc_scan_trgo")?;
    let mut b = Board::new();
    for (ch, v) in [(1, 0.825), (2, 1.65), (3, 2.475)] {
        b.set_adc_voltage(ch, v).unwrap();
    }
    b.load_elf(&elf).unwrap();
    Some(b)
}
fn buf(b: &Board) -> [u64; 3] {
    [0, 2, 4].map(|o| b.read_memory(0x20000040 + o, MemWidth::U16).unwrap())
}
fn run_checked(b: &mut Board, end: u64) {
    b.run_until(Tick(end));
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
}
fn advance(b: &mut Board, end: u64, step: bool) {
    if step {
        while b.current_tick().0 < end {
            assert!(b.step_one(), "{:?}", b.halt_reason());
        }
    } else {
        run_checked(b, end);
    }
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
}

fn scenario(step: bool) -> Board {
    let mut b = boot().unwrap();
    advance(&mut b, 8211, step);
    assert_eq!(buf(&b), [0, 0, 0]);
    advance(&mut b, 8212, step);
    assert_eq!(buf(&b), [0, 0, 0]);
    advance(&mut b, 8227, step);
    assert_eq!(buf(&b), [1024, 0, 0]);
    advance(&mut b, 8242, step);
    assert_eq!(buf(&b), [1024, 2048, 0]);
    advance(&mut b, 8257, step);
    assert_eq!(buf(&b), [1024, 2048, 3071]);
    b.set_adc_voltage(2, 0.4125).unwrap();
    advance(&mut b, 8286, step);
    assert_eq!(buf(&b), [1024, 2048, 3071]);
    advance(&mut b, 8287, step);
    assert_eq!(buf(&b), [1024, 2048, 3071]);
    advance(&mut b, 8302, step);
    assert_eq!(buf(&b), [1024, 512, 3071]);
    advance(&mut b, 8332, step);
    assert_eq!(buf(&b), [1024, 512, 3071]);
    b
}

#[test]
fn firmware_adc_scan_dma_triggered_by_tim_trgo() {
    let Some(mut b) = boot() else { return };
    run_checked(&mut b, 8211);
    assert_eq!(buf(&b), [0, 0, 0]);
    run_checked(&mut b, 8212);
    assert_eq!(buf(&b), [0, 0, 0]);
    run_checked(&mut b, 8257);
    assert_eq!(buf(&b), [1024, 2048, 3071]);
    b.set_adc_voltage(2, 0.4125).unwrap();
    run_checked(&mut b, 8332);
    assert_eq!(buf(&b), [1024, 512, 3071]);
}

#[test]
fn firmware_adc_scan_step_run_and_restore_are_equivalent() {
    let Some(mut reference) = boot() else { return };
    run_checked(&mut reference, 8257);
    reference.set_adc_voltage(2, 0.4125).unwrap();
    let saved = reference.save_state().unwrap();
    let mut resumed = boot().unwrap();
    resumed.restore_state(&saved).unwrap();
    run_checked(&mut reference, 8332);
    run_checked(&mut resumed, 8332);
    assert_eq!(buf(&reference), [1024, 512, 3071]);
    assert_eq!(
        reference.save_state().unwrap(),
        resumed.save_state().unwrap()
    );
    let stepped = scenario(true);
    let batched = scenario(false);
    assert_eq!(buf(&stepped), buf(&batched));
    assert_eq!(stepped.current_tick(), batched.current_tick());
}

use mimop_core::board::BoardDebug as _;
