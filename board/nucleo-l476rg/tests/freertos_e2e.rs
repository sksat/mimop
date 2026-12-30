use mimop_core::{
    board::{Board as BoardTrait, BoardInput},
    state::SaveState,
    time::Tick,
};
use mimop_nucleo_l476rg::NucleoL476rg as Board;
use mimop_testkit::firmware::build_l476_freertos;
use std::sync::OnceLock;

const END: u64 = 800_000;
const RX: [(u64, u8); 3] = [(100_000, b'o'), (130_000, b'k'), (160_000, b'\n')];

fn boot() -> Option<Board> {
    static FW: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let elf = FW
        .get_or_init(|| build_l476_freertos(env!("CARGO_MANIFEST_DIR")))
        .as_ref()?;
    let mut b = Board::new();
    b.load_elf(elf).unwrap();
    Some(b)
}
fn run(b: &mut Board, end: u64) {
    b.run_until(Tick(end));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}

#[test]
fn scheduler_fp_basepri_and_uart() {
    let Some(mut b) = boot() else { return };
    let mut edges = vec![];
    let mut lazy = false;
    let mut led = false;
    let mut rx = RX.into_iter().peekable();
    while b.current_tick().0 < END {
        if rx.peek().is_some_and(|p| p.0 == b.current_tick().0) {
            b.push_uart_rx(0, rx.next().unwrap().1);
        }
        assert!(b.step_one(), "{}", b.debug_summary());
        if b.soc().cpu().xpsr() & 511 == 14 {
            lazy |= b.soc().scs().read(0xe000_ef34).unwrap() & 1 != 0;
        }
        if b.led_on() != led {
            edges.push(b.current_tick().0);
            led = !led;
        }
    }
    assert!(lazy);
    assert_eq!(b.sys_clk_hz(), 16_000_000);
    // markers.h in the shared CM4F fixture, linked in the contiguous SRAM2 alias.
    let m: [u32; 22] =
        std::array::from_fn(|i| b.soc().peek(0x2001_f000 + i as u32 * 4, 4).unwrap());
    assert_eq!(&m[..2], &[0, 0x444f_4e45], "{m:?}");
    assert!(m[2] > 0 && m[11] > 0 && m[12] > 0);
    assert_eq!(&m[4..11], &[255, 7, 10, 1, 1, 3, 0]);
    assert_eq!(&m[13..], &[1, 1, 0x50, 4, 1, 2, 3, 4, 4]);
    assert_eq!(edges.len(), 4);
    for pair in edges.windows(2) {
        assert!((pair[1] - pair[0]).abs_diff(80_000) < 100, "{edges:?}");
    }
    let text = String::from_utf8(b.drain_uart_tx(0)).unwrap();
    let expected =
        include_str!("../../nucleo-f411re/tests/firmware-freertos/expected/freertos_demo.txt");
    let idle = text.lines().find(|s| s.starts_with("IDLE ")).unwrap();
    assert!(idle[5..].parse::<u32>().unwrap() > 0);
    assert_eq!(text, expected.replace("IDLE *", idle));
}
#[test]
fn restore_during_rx_matches_batched_run() {
    let Some(mut b) = boot() else { return };
    let Some(mut restored) = boot() else { return };
    for (time, byte) in RX {
        run(&mut b, time);
        b.push_uart_rx(0, byte);
        if time == 100_000 {
            run(&mut b, time + 1);
            restored.restore_state(&b.save_state().unwrap()).unwrap();
        } else {
            run(&mut restored, time);
            restored.push_uart_rx(0, byte);
        }
    }
    run(&mut b, END);
    while restored.current_tick().0 < END {
        let end = (restored.current_tick().0 + 7919).min(END);
        run(&mut restored, end);
    }
    assert!(b.soc().sleep_ff_ticks() > END / 2);
    assert_eq!(b.soc().peek(0x2001_f004, 4), Some(0x444f_4e45));
    assert!(b.save_state().unwrap() == restored.save_state().unwrap());
}

#[test]
fn freertos_step_prefix_matches_batch() {
    let Some(mut stepped) = boot() else { return };
    let Some(mut batch) = boot() else { return };
    for _ in 0..10000 {
        assert!(stepped.step_one(), "{}", stepped.debug_summary());
    }
    batch.run_until(stepped.current_tick());
    assert!(
        stepped.save_state().unwrap() == batch.save_state().unwrap(),
        "tick {:?}",
        stepped.current_tick()
    );
}

use mimop_core::board::BoardSignals as _;
