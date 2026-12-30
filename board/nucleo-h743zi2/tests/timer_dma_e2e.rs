use common::*;
use mimop_core::{
    board::Board as BoardTrait, board_io::BoardSignals, state::SaveState, time::Tick,
};
mod common;
fn trace(mut b: Board, step: bool) -> (Vec<(u64, bool)>, Vec<u8>) {
    let mut e = Vec::new();
    let mut old = b.gpio_pad_levels().unwrap() & (1 << 16) != 0;
    while b.current_tick().0 < 200 {
        let t = b.current_tick().0 + 1;
        if step {
            assert!(b.step_one(), "{:?}", b.halt_reason());
        } else {
            b.run_until(Tick(t));
        }
        let now = b.gpio_pad_levels().unwrap() & (1 << 16) != 0;
        if now != old {
            e.push((b.current_tick().0, now));
            old = now;
        }
    }
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
    (e, b.save_state().unwrap())
}
#[test]
fn firmware_tim_update_dma_drives_pwm_duty_table() {
    let Some(a) = boot("tim_dma_pwm") else { return };
    let b = boot("tim_dma_pwm").unwrap();
    let (x, s) = trace(a, false);
    let (y, _) = trace(b, true);
    // CC3E drives PB0 while CNT < CCR3 before CEN. With OC3PE, the DMA beat
    // written at update N becomes active at update N + 1, so the 4/8/12/16
    // table appears one period after the initial CCR3 = 4.
    assert_eq!(
        x,
        [
            (48, true),
            (57, false),
            (73, true),
            (77, false),
            (93, true),
            (97, false),
            (113, true),
            (121, false),
            (133, true),
            (145, false),
            (153, true),
            (169, false),
            (173, true),
            (177, false),
            (193, true),
        ]
    );
    assert_eq!(x, y);
    assert!(!s.is_empty());
}
#[test]
fn firmware_tim_dma_midrun_restore_continues_identically() {
    let Some(mut a) = boot("tim_dma_pwm") else {
        return;
    };
    a.run_until(Tick(73));
    assert!(!a.is_halted(), "{:?}", a.halt_reason());
    let s = a.save_state().unwrap();
    let mut b = boot("tim_dma_pwm").unwrap();
    b.restore_state(&s).unwrap();
    a.run_until(Tick(120));
    b.run_until(Tick(120));
    assert!(!a.is_halted(), "{:?}", a.halt_reason());
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}
