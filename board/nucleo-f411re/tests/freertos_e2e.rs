use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::state::SaveState;
use essiun_core::time::Tick;
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::gpio::PortId;
use essiun_testkit::firmware_pins::{KnownBuild, check};
use std::sync::OnceLock;

const MARKERS: u32 = 0x2001_f000;
const DONE: u32 = 0x444f_4e45;
const END: u64 = 800_000;
// main.c blink() delays 5 ticks; FreeRTOSConfig.h sets configTICK_RATE_HZ to 1000.
const HSI_HZ: u64 = 16_000_000;
const RTOS_TICK_HZ: u64 = 1_000;
const BLINK_PERIOD_TICKS: u64 = 5 * HSI_HZ / RTOS_TICK_HZ;
// A ready task can switch after the SysTick handler and PendSV path complete.
const SWITCH_LATENCY_BOUND: u64 = 100;
const KNOWN: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "b125dd9e793aeaff",
        toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
        values: &[
            ("done", 690_861),
            ("first_systick_entry", 51_231),
            ("first_rx_entry", 100_001),
            ("fp_iters_0", 24),
            ("fp_iters_1", 41),
            ("idle_at_done", 31),
        ],
    },
    KnownBuild {
        fingerprint: "52d04464e5861711",
        toolchain: "arm-none-eabi-gcc 13.2.1 (ubuntu-24.04 15:13.2.rel1-2, CI)",
        values: &[
            ("done", 690_980),
            ("first_systick_entry", 51_314),
            ("first_rx_entry", 100_001),
            ("fp_iters_0", 24),
            ("fp_iters_1", 41),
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
    pub const FP_BAD: usize = 10;
    pub const FP_ITERS: usize = 11;
    pub const HIGH_COUNT: usize = 13;
    pub const BLINK: usize = 21;
    pub const COUNT: usize = 22;
}
static ELF: OnceLock<Option<Vec<u8>>> = OnceLock::new();
fn firmware() -> Option<&'static Vec<u8>> {
    ELF.get_or_init(|| essiun_testkit::firmware::build_f411_freertos(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}
fn marker(board: &NucleoF411reSystem, word: u32) -> u32 {
    board.soc().peek(MARKERS + word * 4, 4).unwrap()
}
fn inject(board: &mut NucleoF411reSystem, tick: u64) {
    match tick {
        100_000 => board.push_uart_rx(0, b'o'),
        130_000 => board.push_uart_rx(0, b'k'),
        160_000 => board.push_uart_rx(0, b'\n'),
        _ => {}
    }
}
#[derive(Debug, PartialEq, Eq)]
struct Trace {
    snapshot: essiun_stm32f411::snapshot::Stm32f411Snapshot,
    frames: Vec<essiun_stm32f411::usart::TxFrame>,
    edges: Vec<essiun_stm32f411::bus::PadEdge>,
    markers: Vec<u32>,
}
fn take_trace(board: &mut NucleoF411reSystem) -> Trace {
    Trace {
        snapshot: board.snapshot(),
        frames: board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2),
        edges: board
            .soc_mut()
            .bus_mut()
            .take_pad_edges()
            .into_iter()
            .filter(|e| e.port == PortId::A && e.pin == 5)
            .collect(),
        markers: (0..word::COUNT as u32).map(|i| marker(board, i)).collect(),
    }
}
fn advance_with_rx(board: &mut NucleoF411reSystem, end: u64) {
    for injection in [100_000, 130_000, 160_000] {
        if board.current_tick().0 < injection && injection < end {
            board.run_until(Tick(injection));
        }
        if board.current_tick().0 == injection && injection < end {
            inject(board, injection);
        }
    }
    board.run_until(Tick(end));
}

#[test]
fn freertos_board_restore_across_uart_rx() {
    let Some(elf) = firmware() else { return };
    let start = std::time::Instant::now();
    for split in [99_999, 100_001, 129_999, 130_001, 159_999, 160_001] {
        let mut reference = NucleoF411reSystem::new();
        reference.load_elf(elf).unwrap();
        reference.soc_mut().bus_mut().set_pad_edge_recording(true);
        advance_with_rx(&mut reference, split);
        let _prefix = take_trace(&mut reference);
        let bytes = reference.save_state().unwrap();
        let mut restored = NucleoF411reSystem::new();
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
    eprintln!("FreeRTOS Nucleo restore: {:.2?}", start.elapsed());
}
fn run(
    elf: &[u8],
    end: u64,
    chunk: Option<u64>,
) -> (
    NucleoF411reSystem,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<u32>,
    u32,
) {
    let mut board = NucleoF411reSystem::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    let mut first_systick = None;
    let mut first_rx = None;
    let mut done = None;
    let mut idle_at_done = None;
    let mut lazy_pendsv_entries = 0;
    let mut previous_ipsr = 0;
    let mut next_injection = 100_000;
    while board.current_tick().0 < end {
        let now = board.current_tick().0;
        if now == next_injection {
            inject(&mut board, now);
            next_injection = match now {
                100_000 => 130_000,
                130_000 => 160_000,
                _ => u64::MAX,
            };
        }
        let limit = end.min(next_injection);
        if let Some(size) = chunk {
            if size == 0 {
                assert!(board.step_one(), "{:?}", board.halt_reason());
                let snapshot = board.snapshot();
                let ipsr = snapshot.cpu.xpsr & 0x1ff;
                if ipsr == 14 && previous_ipsr != 14 && snapshot.scs.fpccr & 1 != 0 {
                    lazy_pendsv_entries += 1;
                }
                previous_ipsr = ipsr;
                if ipsr == 15 && first_systick.is_none() {
                    first_systick = Some(board.current_tick().0);
                }
                if ipsr == 54 && first_rx.is_none() {
                    first_rx = Some(board.current_tick().0);
                }
            } else {
                board.run_until(Tick(limit.min(now + size)));
            }
        } else {
            board.run_until(Tick(limit));
        }
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        assert_eq!(
            marker(&board, word::FAIL as u32),
            0,
            "firmware FAIL at {}",
            board.current_tick().0
        );
        if done.is_none() && marker(&board, word::DONE as u32) == DONE {
            done = Some(board.current_tick().0);
            idle_at_done = Some(marker(&board, word::IDLE as u32));
        }
    }
    (
        board,
        first_systick,
        first_rx,
        done,
        idle_at_done,
        lazy_pendsv_entries,
    )
}
fn transcript(trace: &Trace) -> String {
    String::from_utf8(trace.frames.iter().map(|f| f.data as u8).collect()).unwrap()
}
#[test]
fn freertos_scheduler_uart_fp_basepri_blink_and_sleep() {
    let Some(elf) = firmware() else { return };
    let (mut board, _, _, _, _, _) = run(elf, END, Some(10_000));
    let trace = take_trace(&mut board);
    assert_eq!(trace.markers[word::DONE], DONE);
    assert_eq!(trace.markers[word::READY], 255);
    assert_eq!(trace.markers[word::COUNTER], 7);
    assert_eq!(trace.markers[word::QUEUE_SUM], 10);
    assert_eq!(trace.markers[word::TIMER], 1);
    assert_eq!(trace.markers[word::NOTIFY], 1);
    assert_eq!(trace.markers[word::RX], 3);
    assert_eq!(trace.markers[word::FP_BAD], 0);
    assert!(trace.markers[word::FP_ITERS] > 0 && trace.markers[word::FP_ITERS + 1] > 0);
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
    let actual = transcript(&trace)
        .lines()
        .map(|line| {
            if line.starts_with("IDLE ") {
                "IDLE *".to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert_eq!(
        actual,
        include_str!("firmware-freertos/expected/freertos_demo.txt")
    );
}
#[test]
fn freertos_step_and_chunking_agree() {
    let Some(elf) = firmware() else { return };
    let (mut stepped, systick, rx, done, idle_at_done, lazy_pendsv_entries) =
        run(elf, END, Some(0));
    let reference = take_trace(&mut stepped);
    assert!(systick.is_some() && rx.is_some());
    assert!(lazy_pendsv_entries > 0, "no PendSV entry with FPCCR.LSPACT");
    assert_eq!(reference.markers[word::FP_BAD], 0);
    eprintln!("PendSV entries with FPCCR.LSPACT: {lazy_pendsv_entries}");
    for chunk in [1, 7, 1_000, 7_919, 10_000, 65_536] {
        let (mut board, _, _, _, _, _) = run(elf, END, Some(chunk));
        assert_eq!(take_trace(&mut board), reference, "chunk={chunk}");
    }
    let (mut board, _, _, _, _, _) = run(elf, END, None);
    assert_eq!(take_trace(&mut board), reference, "one shot");
    let done = done.expect("DONE marker");
    let fp0 = marker(&stepped, word::FP_ITERS as u32);
    let fp1 = marker(&stepped, word::FP_ITERS as u32 + 1);
    check(
        "f411 freertos_e2e",
        elf,
        KNOWN,
        &[
            ("done", done),
            ("first_systick_entry", systick.unwrap()),
            ("first_rx_entry", rx.unwrap()),
            ("fp_iters_0", u64::from(fp0)),
            ("fp_iters_1", u64::from(fp1)),
            ("idle_at_done", u64::from(idle_at_done.unwrap())),
        ],
    );
}
