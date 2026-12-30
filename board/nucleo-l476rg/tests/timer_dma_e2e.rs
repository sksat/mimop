use mimop_core::{
    board::Board as BoardTrait, board_io::BoardSignals, state::SaveState, time::Tick,
};
use mimop_nucleo_l476rg::NucleoL476rg as Board;
use mimop_testkit::firmware::build_l476_asm;

fn boot() -> Option<Board> {
    let e = build_l476_asm(env!("CARGO_MANIFEST_DIR"), "tim_dma_pwm")?;
    let mut b = Board::new();
    b.load_elf(&e).unwrap();
    Some(b)
}
fn trace(mut b: Board, step: bool) -> (Vec<(u64, bool)>, Vec<u8>) {
    let mut edges = Vec::new();
    let mut old = b.gpio_pad_levels().unwrap() & (1 << 6) != 0;
    while b.current_tick().0 < 200 {
        let target = b.current_tick().0 + 1;
        if step {
            assert!(b.step_one(), "{:?}", b.halt_reason());
        } else {
            b.run_until(Tick(target));
        }
        let now = b.gpio_pad_levels().unwrap() & (1 << 6) != 0;
        if now != old {
            edges.push((b.current_tick().0, now));
            old = now;
        }
    }
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
    (edges, b.save_state().unwrap())
}
#[test]
fn firmware_tim_update_dma_drives_pwm_duty_table() {
    let Some(a) = boot() else { return };
    let b = boot().unwrap();
    let (run, state) = trace(a, false);
    let (step, _) = trace(b, true);
    // CC1E raises the pad while CNT < CCR1 before CEN. With OC1PE, the DMA beat
    // written at update N becomes active at update N + 1, so the 4/8/12/16
    // table shows up one period late after the initial CCR1 = 4.
    let expected = vec![
        (57, true),
        (66, false),
        (82, true),
        (86, false),
        (102, true),
        (106, false),
        (122, true),
        (130, false),
        (142, true),
        (154, false),
        (162, true),
        (178, false),
        (182, true),
        (186, false),
    ];
    assert_eq!(run, expected);
    assert_eq!(run, step);
    assert!(!state.is_empty());
}
#[test]
fn firmware_tim_dma_midrun_restore_continues_identically() {
    let Some(mut a) = boot() else { return };
    a.run_until(Tick(73));
    assert!(!a.is_halted(), "{:?}", a.halt_reason());
    let saved = a.save_state().unwrap();
    let mut b = boot().unwrap();
    b.restore_state(&saved).unwrap();
    a.run_until(Tick(120));
    b.run_until(Tick(120));
    assert!(!a.is_halted(), "{:?}", a.halt_reason());
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}
