//! RM0008 §§24.4, 24.7. Two independent HAL echo nodes on a 125 kbit/s cable.
use mimop::{Board, can::*};
use mimop_blue_pill::BluePill;

#[test]
fn echo_replay() {
    let Some(fw) = mimop_testkit::firmware::build_f103_hal(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut session = CanSession::default();
    for _ in 0..2 {
        let mut board = BluePill::new();
        board.load_elf(&fw.can_echo).unwrap();
        session.add(Box::new(board), &[0]).unwrap();
    }
    let rate = Timing::new(8_000_000);
    let host = session.bus.attach(rate, false);
    session.bus.attach(rate, true);
    let frame = CanFrame::data(0x123, false, &[1, 2, 3]).unwrap();
    session
        .bus
        .inject(host, 5_000_000_000, frame.clone())
        .unwrap();
    session.run_until(5_100_000_000).unwrap();
    let checkpoint = session.save_state().unwrap();
    let trace = session.run_until(7_000_000_000).unwrap();
    assert!(
        trace
            .iter()
            .any(|e| e.kind == Kind::Delivered && e.frame == frame && e.transmitters == [0, 1]),
        "{trace:?}"
    );
    session.restore_state(&checkpoint).unwrap();
    assert_eq!(session.run_until(7_000_000_000).unwrap(), trace);
}
mod cable {
    use mimop_blue_pill::BluePill as Dut;
    include!("../../tests/can.rs");
}
