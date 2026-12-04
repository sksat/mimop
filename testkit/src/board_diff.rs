//! Differential public-board-API replay. Each operation is applied to two
//! fresh boards; only the fast side calls `run_until`, while the reference
//! advances one scheduler step at a time. Observations are checked after
//! every operation, so interactions across UI slices, inputs, and reloads
//! cannot hide a transient mismatch.

use essiun_core::assert_dsl::MemWidth;
use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::debug::BreakpointId;
use essiun_core::time::Tick;
use proptest::prelude::*;
use std::fmt::Debug;

#[derive(Clone, Debug)]
pub enum Op<E> {
    Run(u64),
    RunSplit(u64, Vec<u64>),
    PushUartRx { port: u8, byte: u8 },
    PushUartRxPaced { port: u8, bytes: Vec<u8> },
    SetBaudOverride { port: u8, baud: Option<u32> },
    Reload(usize),
    Ext(E),
}

pub fn strategy<E: Clone + Debug + 'static>(
    ext: impl Strategy<Value = E> + 'static,
) -> impl Strategy<Value = (usize, Vec<Op<E>>)> {
    let run = prop_oneof![4 => (1u64..300).prop_map(Op::Run), 4 => (300u64..30_000).prop_map(Op::Run),
        3 => (1u64..30_000, prop::collection::vec(1u64..30_000, 1..4)).prop_map(|(n, cuts)| Op::RunSplit(n, cuts))];
    let other = prop_oneof![
        2 => (0u8..2, any::<u8>()).prop_map(|(port, byte)| Op::PushUartRx { port, byte }),
        2 => (0u8..2, prop::collection::vec(any::<u8>(), 1..4)).prop_map(|(port, bytes)| Op::PushUartRxPaced { port, bytes }),
        1 => (0u8..2, prop::option::of(prop_oneof![Just(9600u32), Just(115200u32)])).prop_map(|(port, baud)| Op::SetBaudOverride { port, baud }),
        1 => (0usize..8).prop_map(Op::Reload),
        3 => ext.prop_map(Op::Ext),
    ];
    (
        0usize..5,
        prop::collection::vec(prop_oneof![5 => run, 4 => other], 1..13),
    )
        .prop_filter(
            "99,000 generated ticks plus 1,000 startup ticks",
            |(_, ops)| {
                ops.iter()
                    .map(|op| match op {
                        Op::Run(n) | Op::RunSplit(n, _) => *n,
                        _ => 0,
                    })
                    .sum::<u64>()
                    <= 99_000
            },
        )
}

pub struct Config<B, E> {
    pub make: fn() -> B,
    pub firmware: Vec<Vec<u8>>,
    pub ports: u8,
    pub probes: Vec<u64>,
    pub final_ranges: Vec<(u64, u64)>,
    pub extension: fn(&mut B, &E, &mut Vec<BreakpointId>, bool),
    pub extra: fn(&B) -> String,
    /// AVR can use its SoC's independent reference stepper here.
    pub reference_step: fn(&mut B) -> bool,
}

pub struct ResultBoards<B> {
    pub fast: B,
    pub reference: B,
}

pub fn board_step<B: BoardSystem>(b: &mut B) -> bool {
    b.step_one()
}

/// Advance to an absolute deadline. Absolute deadlines matter for split
/// runs: an instruction that overshoots one cut (multi-cycle AVR
/// instructions) must not push the later cuts back, exactly like the web
/// bridge, which computes every sub-slice end from the slice start.
fn advance_to<B: BoardSystem>(b: &mut B, limit: Tick, fast: bool, step: fn(&mut B) -> bool) {
    if fast {
        b.run_until(limit);
    } else {
        while b.current_tick().0 < limit.0 && !b.is_halted() {
            if !step(b) {
                break;
            }
        }
    }
}

fn advance<B: BoardSystem>(b: &mut B, n: u64, fast: bool, step: fn(&mut B) -> bool) {
    let limit = Tick(b.current_tick().0.saturating_add(n));
    advance_to(b, limit, fast, step);
}

/// Absolute sub-slice deadlines of `RunSplit(n, cuts)` started at `start`.
fn split_deadlines(start: u64, n: u64, cuts: &[u64]) -> Vec<Tick> {
    let mut rel: Vec<u64> = cuts.iter().copied().filter(|&c| c > 0 && c < n).collect();
    rel.push(n);
    rel.sort_unstable();
    rel.dedup();
    rel.into_iter()
        .map(|c| Tick(start.saturating_add(c)))
        .collect()
}

fn observe<B: BoardSystem>(
    b: &mut B,
    ports: u8,
    probes: &[u64],
    extra: fn(&B) -> String,
    tx: &mut [Vec<u8>],
) -> String {
    for port in 0..ports {
        tx[usize::from(port)].extend(b.drain_uart_tx(port));
    }
    let regs = b.cpu_registers();
    let entries: Vec<_> = regs
        .iter_entries()
        .into_iter()
        .map(|r| (r.name, r.value.as_u64(), r.value.bit_width()))
        .collect();
    let memory: Vec<_> = probes
        .iter()
        .map(|&a| {
            (
                a,
                b.read_memory(a, MemWidth::U8),
                b.read_memory(a, MemWidth::U32),
            )
        })
        .collect();
    let snapshot: serde_json::Value =
        serde_json::from_str(&b.snapshot_all_json()).expect("valid snapshot JSON");
    format!(
        "{:?}",
        (
            b.current_tick().0,
            b.is_halted(),
            b.halt_reason(),
            tx,
            b.led_states(),
            b.gpio_output_state(),
            entries,
            memory,
            snapshot,
            (
                b.dma_snapshot_json(),
                b.pio_snapshot_json(),
                b.snapshot_capabilities_json()
            ),
            (b.profile_json(), b.debug_summary(), extra(b))
        )
    )
}

pub fn replay<B: BoardSystem + BoardControl, E: Debug>(
    cfg: &Config<B, E>,
    start_fw: usize,
    ops: &[Op<E>],
) -> ResultBoards<B> {
    assert!(!cfg.firmware.is_empty());
    let mut fast = (cfg.make)();
    let mut reference = (cfg.make)();
    fast.load_firmware(&cfg.firmware[start_fw % cfg.firmware.len()])
        .expect("initial firmware fast");
    reference
        .load_firmware(&cfg.firmware[start_fw % cfg.firmware.len()])
        .expect("initial firmware reference");
    let mut fast_tx = vec![Vec::new(); usize::from(cfg.ports)];
    let mut ref_tx = fast_tx.clone();
    let mut fast_breaks = Vec::new();
    let mut ref_breaks = Vec::new();
    let mut compare = |fast: &mut B, reference: &mut B, what: &str| {
        let a = observe(fast, cfg.ports, &cfg.probes, cfg.extra, &mut fast_tx);
        let b = observe(reference, cfg.ports, &cfg.probes, cfg.extra, &mut ref_tx);
        assert_eq!(
            a, b,
            "{what}, start firmware {start_fw}, operations: {ops:#?}"
        );
    };
    for (index, op) in ops.iter().enumerate() {
        if let Op::RunSplit(n, cuts) = op {
            // Both sides start at the same tick (checked after the previous
            // op); compare after every sub-slice, not only at the end.
            let start = fast.current_tick().0;
            for (cut, limit) in split_deadlines(start, *n, cuts).into_iter().enumerate() {
                advance_to(&mut fast, limit, true, cfg.reference_step);
                advance_to(&mut reference, limit, false, cfg.reference_step);
                compare(
                    &mut fast,
                    &mut reference,
                    &format!("op index {index}, sub-slice {cut}"),
                );
            }
            continue;
        }
        for (b, is_fast, breaks) in [
            (&mut fast, true, &mut fast_breaks),
            (&mut reference, false, &mut ref_breaks),
        ] {
            match op {
                Op::Run(n) => advance(b, *n, is_fast, cfg.reference_step),
                Op::RunSplit(..) => unreachable!("handled above"),
                Op::PushUartRx { port, byte } => b.push_uart_rx(*port, *byte),
                Op::PushUartRxPaced { port, bytes } => {
                    for &byte in bytes {
                        b.push_uart_rx_paced(*port, byte);
                    }
                }
                Op::SetBaudOverride { port, baud } => b.set_uart_rx_baud_override(*port, *baud),
                Op::Reload(which) => {
                    b.load_firmware(&cfg.firmware[which % cfg.firmware.len()])
                        .expect("reload firmware");
                    breaks.clear();
                }
                Op::Ext(ext) => (cfg.extension)(b, ext, breaks, is_fast),
            }
        }
        compare(&mut fast, &mut reference, &format!("op index {index}"));
    }
    for &(start, end) in &cfg.final_ranges {
        for addr in (start..end).step_by(4) {
            assert_eq!(
                fast.read_memory(addr, MemWidth::U32),
                reference.read_memory(addr, MemWidth::U32),
                "final memory at {addr:#x}, start firmware {start_fw}, operations: {ops:#?}"
            );
        }
    }
    ResultBoards { fast, reference }
}

pub fn proptest_config() -> ProptestConfig {
    ProptestConfig {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(20),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}
