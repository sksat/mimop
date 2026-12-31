use mimop::board::{Board, BoardInput};
use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_blue_pill::BluePill;
use mimop_stm32f103::gpio::PortId;
use mimop_testkit::firmware_pins::{KnownBuild, check};
use std::sync::OnceLock;

const MARKERS: u32 = 0x2000_4000;
const DONE: u32 = 0x444f_4e45;
const END: u64 = 400_000;
// main.c blink() delays 5 ticks; FreeRTOSConfig.h sets configTICK_RATE_HZ to 1000.
const HSI_HZ: u64 = 8_000_000;
const RTOS_TICK_HZ: u64 = 1_000;
const BLINK_PERIOD_TICKS: u64 = 5 * HSI_HZ / RTOS_TICK_HZ;
// A ready task can switch after the SysTick handler and PendSV path complete.
const SWITCH_LATENCY_BOUND: u64 = 100;
const KNOWN: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "81273e2b893dad1d",
        toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
        values: &[
            ("tx_first", 27970),
            ("tx_last", 364427),
            ("done", 363169),
            ("first_systick_entry", 33977),
            ("first_rx_entry", 50109),
            ("reg_iters_0", 17),
            ("reg_iters_1", 36),
            ("idle_at_done", 31),
        ],
    },
    KnownBuild {
        fingerprint: "36f73b781e788d11",
        toolchain: "arm-none-eabi-gcc 13.2.1 (Ubuntu 24.04)",
        values: &[
            ("tx_first", 28106),
            ("tx_last", 364554),
            ("done", 363292),
            ("first_systick_entry", 34060),
            ("first_rx_entry", 50001),
            ("reg_iters_0", 17),
            ("reg_iters_1", 36),
            ("idle_at_done", 31),
        ],
    },
    KnownBuild {
        fingerprint: "f9d1473652040394",
        toolchain: "arm-none-eabi-gcc 14.2.1 (ubuntu-26.04 15:14.2.rel1-1)",
        values: &[
            ("tx_first", 28_007),
            ("tx_last", 364_464),
            ("done", 363_202),
            ("first_systick_entry", 34_005),
            ("first_rx_entry", 50_001),
            ("reg_iters_0", 17),
            ("reg_iters_1", 36),
            ("idle_at_done", 31),
        ],
    },
];
// Word offsets must match struct markers in firmware-freertos/markers.h.
mod word {
    pub const FAIL: usize = 0;
    pub const DONE: usize = 1;
    pub const IDLE: usize = 2;
    pub const READY: usize = 4;
    pub const COUNTER: usize = 5;
    pub const QUEUE_SUM: usize = 6;
    pub const TIMER: usize = 7;
    pub const NOTIFY: usize = 8;
    pub const RX: usize = 9;
    pub const REG_BAD: usize = 10;
    pub const REG_ITERS: usize = 11;
    pub const HIGH_COUNT: usize = 13;
    pub const BLINK: usize = 21;
    pub const COUNT: usize = 22;
}
static ELF: OnceLock<Option<Vec<u8>>> = OnceLock::new();
fn firmware() -> Option<&'static Vec<u8>> {
    ELF.get_or_init(|| mimop_testkit::firmware::build_f103_freertos(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}
fn marker(board: &BluePill, word: u32) -> u32 {
    board.soc().peek(MARKERS + word * 4, 4).unwrap()
}
const INPUT: [(u64, u8); 3] = [(50_000, b'o'), (65_000, b'k'), (80_000, b'\n')];
#[derive(Debug, PartialEq, Eq)]
struct Trace {
    snapshot: mimop_stm32f103::snapshot::Stm32f103Snapshot,
    frames: Vec<mimop_stm32f103::usart::TxFrame>,
    edges: Vec<mimop_stm32f103::bus::PadEdge>,
    markers: Vec<u32>,
}
fn take_trace(board: &mut BluePill) -> Trace {
    Trace {
        snapshot: board.snapshot(),
        frames: board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 9),
        edges: board
            .soc_mut()
            .bus_mut()
            .take_pad_edges()
            .into_iter()
            .filter(|e| e.port == PortId::C && e.pin == 13)
            .collect(),
        markers: (0..word::COUNT as u32).map(|i| marker(board, i)).collect(),
    }
}
fn advance_with_rx(board: &mut BluePill, end: u64) {
    for (tick, byte) in INPUT {
        if board.current_tick().0 <= tick && tick < end {
            board.run_until(Tick(tick));
            board.push_uart_rx(0, byte);
        }
    }
    board.run_until(Tick(end));
}

#[test]
fn freertos_board_restore_across_uart_rx() {
    let Some(elf) = firmware() else { return };
    for split in [49_999, 50_001, 64_999, 65_001, 79_999, 80_001] {
        let mut reference = BluePill::new();
        reference.load_elf(elf).unwrap();
        reference.soc_mut().bus_mut().set_pad_edge_recording(true);
        advance_with_rx(&mut reference, split);
        let _prefix = take_trace(&mut reference);
        let bytes = reference.save_state().unwrap();
        let mut restored = BluePill::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.save_state().unwrap(), bytes);
        restored.soc_mut().bus_mut().set_pad_edge_recording(true);
        advance_with_rx(&mut reference, END);
        advance_with_rx(&mut restored, END);
        let left = take_trace(&mut reference);
        let right = take_trace(&mut restored);
        assert_eq!(left, right, "post-split trace at {split}");
        assert_eq!(
            reference.save_state().unwrap(),
            restored.save_state().unwrap(),
            "state at {split}"
        );
    }
}
#[derive(Default)]
struct Observations {
    systick: Option<u64>,
    rx: Option<u64>,
    done: Option<u64>,
    idle_at_done: u32,
    exceptions: u32,
}

fn run(elf: &[u8], chunk: u64) -> (Trace, Observations) {
    let mut board = BluePill::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    let mut obs = Observations::default();
    let mut input = INPUT.into_iter().peekable();
    while board.current_tick().0 < END {
        let now = board.current_tick().0;
        if let Some((_, byte)) = input.next_if(|&(tick, _)| tick == now) {
            board.push_uart_rx(0, byte);
        }
        if chunk == 0 {
            assert!(board.step_one(), "{:?}", board.halt_reason());
            let tick = board.current_tick().0;
            // PM0056 IPSR exception numbers, RM0008 Table 63 USART1 IRQ37.
            match board.soc().cpu().xpsr() & 0x1ff {
                n @ (11 | 14) => obs.exceptions |= 1 << n,
                15 => {
                    obs.systick.get_or_insert(tick);
                }
                53 => {
                    obs.rx.get_or_insert(tick);
                }
                _ => {}
            }
            if obs.done.is_none() && marker(&board, word::DONE as u32) == DONE {
                obs.done = Some(tick);
                obs.idle_at_done = marker(&board, word::IDLE as u32);
            }
        } else {
            let limit = input.peek().map_or(END, |&(tick, _)| tick);
            board.run_until(Tick(limit.min(now + chunk)));
        }
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        assert_eq!(
            marker(&board, word::FAIL as u32),
            0,
            "firmware FAIL at {now}"
        );
    }
    (take_trace(&mut board), obs)
}
#[test]
fn freertos_scheduler_uart_reg_basepri_blink_and_sleep() {
    let Some(elf) = firmware() else { return };
    let (trace, _) = run(elf, 10_000);
    assert_eq!(trace.snapshot.scs.systick_rvr, 7999);
    assert_eq!(trace.snapshot.usart[0].brr, 69);
    assert_eq!(trace.markers[word::DONE], DONE);
    assert_eq!(trace.markers[word::READY], 255);
    assert_eq!(trace.markers[word::COUNTER], 7);
    assert_eq!(trace.markers[word::QUEUE_SUM], 10);
    assert_eq!(trace.markers[word::TIMER], 1);
    assert_eq!(trace.markers[word::NOTIFY], 1);
    assert_eq!(trace.markers[word::RX], 3);
    assert_eq!(trace.markers[word::REG_BAD], 0);
    assert!(trace.markers[word::REG_ITERS] > 0 && trace.markers[word::REG_ITERS + 1] > 0);
    assert_eq!(
        &trace.markers[word::HIGH_COUNT..word::BLINK],
        &[1, 1, 0x50, 4, 1, 2, 3, 4]
    );
    assert_eq!(trace.markers[word::BLINK], 4);
    assert!(trace.markers[word::IDLE] > 0);
    assert!(trace.snapshot.sleep.is_some());
    assert!(trace.snapshot.executed_instructions < END / 2);
    assert_eq!(trace.edges.len(), 4);
    for pair in trace.edges.windows(2) {
        assert!(
            pair[1].tick.0.abs_diff(pair[0].tick.0 + BLINK_PERIOD_TICKS) < SWITCH_LATENCY_BOUND,
            "edges={:?}",
            trace.edges
        );
    }
    let actual: Vec<u8> = trace.frames.iter().map(|f| f.data as u8).collect();
    assert_eq!(
        String::from_utf8(actual).unwrap(),
        include_str!("firmware-freertos/expected/freertos_demo.txt")
    );
}

#[test]
fn freertos_step_and_chunking_agree() {
    let Some(elf) = firmware() else { return };
    let (reference, obs) = run(elf, 0);
    assert_eq!(obs.exceptions, (1 << 11) | (1 << 14), "SVC and PendSV");
    for chunk in [1, 7, 1_000, 7_919, 10_000, 65_536, END] {
        assert_eq!(run(elf, chunk).0, reference, "chunk={chunk}");
    }
    check(
        "f103 freertos_e2e",
        elf,
        KNOWN,
        &[
            ("tx_first", reference.frames.first().unwrap().end.0),
            ("tx_last", reference.frames.last().unwrap().end.0),
            ("done", obs.done.expect("DONE marker")),
            ("first_systick_entry", obs.systick.unwrap()),
            ("first_rx_entry", obs.rx.unwrap()),
            ("reg_iters_0", u64::from(reference.markers[word::REG_ITERS])),
            (
                "reg_iters_1",
                u64::from(reference.markers[word::REG_ITERS + 1]),
            ),
            ("idle_at_done", u64::from(obs.idle_at_done)),
        ],
    );
}
