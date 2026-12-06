use essiun_core::{
    board::{BoardControl, BoardSystem, UartRxAccept},
    board_io::BoardInput,
    time::Tick,
};
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::{bus::PadEdge, gpio::PortId, snapshot::Stm32f411Snapshot, usart::TxFrame};

const RVR_PLUS_ONE: u64 = 4096;
const K_SLOW: u64 = 4;
const K_FAST: u64 = 1;
const END: u64 = 160_000;
const ACTIONS: [(u64, Action); 8] = [
    (30_000, Action::Rx(b'x')),
    (60_000, Action::Button(true)),
    (70_000, Action::Rx(b'y')),
    (80_000, Action::Button(false)),
    (110_000, Action::Button(true)),
    (120_000, Action::Button(false)),
    (130_000, Action::Rx(b'z')),
    (145_000, Action::Button(true)),
];

#[derive(Clone, Copy)]
enum Action {
    Rx(u8),
    Button(bool),
}

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    frames: Vec<TxFrame>,
    edges: Vec<PadEdge>,
    snapshot: Stm32f411Snapshot,
    sleep_ff: u64,
    executed: u64,
}

fn run(elf: &[u8], chunk: Option<u64>) -> Trace {
    let mut board = NucleoF411reSystem::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    for (at, action) in ACTIONS.into_iter().chain([(END, Action::Button(false))]) {
        while board.current_tick().0 < at {
            if chunk == Some(0) {
                assert!(board.step_one(), "{:?}", board.halt_reason());
            } else {
                let next = chunk.map_or(at, |n| (board.current_tick().0 + n).min(at));
                board.run_until(Tick(next));
                assert!(!board.is_halted(), "{:?}", board.halt_reason());
            }
        }
        if at != END {
            match action {
                Action::Rx(byte) => assert!(matches!(
                    board.push_uart_rx_paced(0, byte),
                    UartRxAccept::Accepted { .. }
                )),
                Action::Button(pressed) => board.set_button("B1", pressed).unwrap(),
            }
        }
    }
    let snapshot = board.snapshot();
    assert_eq!(snapshot.scs.systick_rvr as u64 + 1, RVR_PLUS_ONE);
    let sleep_ff = board.soc().sleep_ff_ticks();
    let executed = board.soc().executed_instructions();
    let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
    let edges = board
        .soc_mut()
        .bus_mut()
        .take_pad_edges()
        .into_iter()
        .filter(|e| e.port == PortId::A && e.pin == 5)
        .collect();
    Trace {
        frames,
        edges,
        snapshot,
        sleep_ff,
        executed,
    }
}

#[test]
fn bare_metal_irq_echo_exti_systick_wfi_and_chunk_equivalence() {
    let Some(elf) = essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "irq_demo")
    else {
        return;
    };
    let reference = run(&elf, Some(0));
    for chunk in [1, 7, 1009, 20_000] {
        let actual = run(&elf, Some(chunk));
        assert_eq!(actual.frames, reference.frames, "chunk={chunk}");
        assert_eq!(actual.edges, reference.edges, "chunk={chunk}");
        assert_eq!(actual.snapshot, reference.snapshot, "chunk={chunk}");
    }
    let one_shot = run(&elf, None);
    assert_eq!(one_shot.frames, reference.frames);
    assert_eq!(one_shot.edges, reference.edges);
    assert_eq!(one_shot.snapshot, reference.snapshot);
    let bytes: Vec<_> = reference.frames.iter().map(|f| f.data as u8).collect();
    assert_eq!(bytes, b"IRQ ready\r\nxByBzB");
    let markers: Vec<_> = reference
        .frames
        .iter()
        .filter(|f| f.data == b'B' as u16)
        .collect();
    assert_eq!(markers.len(), 3);
    for (frame, press) in markers.into_iter().zip([60_000, 110_000, 145_000]) {
        assert!(
            frame.end.0 >= press && frame.end.0 - press <= 2_000,
            "{frame:?} after {press}"
        );
    }
    assert!(reference.edges.len() >= 10);
    let mut slow_pairs = 0;
    let mut fast_pairs = 0;
    for pair in reference.edges.windows(2) {
        let start = pair[0].tick.0;
        let end = pair[1].tick.0;
        if (start..end).contains(&60_000) {
            continue;
        }
        let divisor = if start >= 60_000 { K_FAST } else { K_SLOW };
        if divisor == K_SLOW {
            slow_pairs += 1;
        } else {
            fast_pairs += 1;
        }
        assert!(
            end.abs_diff(start + divisor * RVR_PLUS_ONE) <= 40,
            "edge spacing {start}..{end}"
        );
    }
    assert!(slow_pairs > 0 && fast_pairs > 0);
    assert!(reference.executed < END / 4);
    assert!(one_shot.sleep_ff > END / 2);
}
