use mimop_core::{
    board::Board as BoardTrait, board_io::BoardSignals, state::SaveState, time::Tick,
};
use mimop_nucleo_g071rb::NucleoG071rb as Board;
use mimop_testkit::firmware::build_m0plus_asm;

fn boot() -> Option<Board> {
    let elf = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "tim_dma_pwm")?;
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    Some(b)
}

fn edges(mut b: Board, stepped: bool) -> (Vec<(u64, bool)>, Vec<u8>) {
    let mut out = Vec::new();
    let mut old = b.gpio_pad_levels().unwrap() & (1 << 6) != 0;
    for tick in 1..=200 {
        if stepped {
            while b.current_tick().0 < tick {
                assert!(b.step_one(), "{}", b.debug_summary());
            }
        } else {
            b.run_until(Tick(tick));
        }
        let now = b.gpio_pad_levels().unwrap() & (1 << 6) != 0;
        if now != old {
            out.push((tick, now));
            old = now;
        }
    }
    let state = b.save_state().unwrap();
    (out, state)
}

#[test]
fn firmware_tim_update_dma_drives_pwm_duty_table() {
    let Some(batch) = boot() else { return };
    let stepped = boot().unwrap();
    let (a, state_a) = edges(batch, false);
    let (b, state_b) = edges(stepped, true);
    assert_eq!(a, b);
    // OC1PE makes each DMA beat (4/8/12/16) active one update later than
    // it is written, after the initial CCR1 = 4.
    assert_eq!(
        a,
        [
            (55, true),
            (62, false),
            (78, true),
            (82, false),
            (98, true),
            (102, false),
            (118, true),
            (126, false),
            (138, true),
            (150, false),
            (158, true),
            (174, false),
            (178, true),
            (182, false),
            (198, true),
        ]
    );
    assert!(!state_a.is_empty() && !state_b.is_empty());
    assert_eq!(
        a.windows(2)
            .step_by(2)
            .map(|w| w[1].0 - w[0].0)
            .collect::<Vec<_>>(),
        [7, 4, 4, 8, 12, 16, 4]
    );
}

#[test]
fn firmware_tim_dma_midrun_restore_continues_identically() {
    let Some(mut a) = boot() else { return };
    a.run_until(Tick(130));
    assert!(!a.is_halted(), "{:?}", a.halt_reason());
    let mut b = Board::new();
    b.restore_state(&a.save_state().unwrap()).unwrap();
    a.run_until(Tick(240));
    b.run_until(Tick(240));
    assert!(!a.is_halted(), "{:?}", a.halt_reason());
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}
