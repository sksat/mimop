use mimop_nucleo_h743zi2::NucleoH743zi2 as Dut;
include!("../../tests/can.rs");

mod fd {
    use super::Dut;
    use mimop::{Board, board::BoardInput, can::*};
    use std::num::NonZeroU32;

    /// The two nodes run Embassy and answer each other's numbers.
    #[test]
    fn embassy_counts_over_two_boards() {
        let Some(f) = mimop_testkit::firmware::build_h743_embassy(env!("CARGO_MANIFEST_DIR"))
        else {
            return;
        };
        let mut session = CanSession::default();
        for pressed in [false, true] {
            let mut board = Dut::new();
            board.load_elf(&f.can_fd).unwrap();
            board.set_button("B1", pressed).unwrap();
            session.add(Box::new(board), &[0]).unwrap();
        }
        let us = 1_000_000;
        let rate = |rate| Timing::from_rate(NonZeroU32::new(rate).unwrap(), None);
        let host = session.bus.source(rate(500_000), rate(2_000_000), 800 * us);
        let start = CanFrame::fd(0x1234_5678, true, true, &[1; 64]).unwrap();
        session.bus.inject(host, 800 * us, start).unwrap();
        session.run_until(1500 * us).unwrap();
        let checkpoint = session.save_state().unwrap();
        let trace = session.run_until(3600 * us).unwrap();
        let frames: Vec<_> = trace
            .iter()
            .filter(|e| e.kind != Kind::Start)
            .map(|e| (e.kind, e.transmitters.clone(), e.frame.data[0]))
            .collect();
        let expected: Vec<_> = (2..=6)
            .map(|n| (Kind::Delivered, vec![usize::from(n % 2 != 0)], n))
            .collect();
        assert_eq!(frames, expected);
        assert!(
            trace
                .iter()
                .all(|e| e.frame.fd && e.frame.brs && e.frame.data.len() == 64)
        );
        session.restore_state(&checkpoint).unwrap();
        assert_eq!(session.run_until(3600 * us).unwrap(), trace);
    }
}
