//! Differential public-board-API replay. Each operation is applied to two
//! fresh boards; only the fast side calls `run_until`, while the reference
//! advances one scheduler step at a time. Observations are checked after
//! every operation, so interactions across UI slices, inputs, and reloads
//! cannot hide a transient mismatch.
//! For longer or alternate local runs: `PROPTEST_CASES=N PROPTEST_RNG_SEED=<n>`.

use essiun_core::assert_dsl::MemWidth;
use essiun_core::board::{BoardControl, BoardSystem, UartRxAccept};
use essiun_core::debug::BreakpointId;
use essiun_core::debug::DebugTarget;
use essiun_core::rtt_poller::{RttPoller, RttPollerConfig};
use essiun_core::time::Tick;
use proptest::prelude::*;
use std::fmt::Debug;

#[derive(Clone, Debug)]
pub enum Op<E> {
    Run(u64),
    RunSplit(u64, Vec<u64>),
    PushUartRx { port: u8, byte: u8 },
    PushUartRxPaced { port: u8, bytes: Vec<u8> },
    RunPastRxDue(u16),
    PollRtt,
    SetBaudOverride { port: u8, baud: Option<u32> },
    Reload(usize),
    Ext(E),
}

pub fn arm_rp2040_watchdog<T: DebugTarget>(
    soc: &mut T,
    load: u16,
    pause_dbg: bool,
    wdsel_resets: bool,
) {
    let mut write = |addr, value: u32| {
        assert_eq!(soc.write_memory(addr, &value.to_le_bytes()), 4);
    };
    write(0x4001_0008, if wdsel_resets { 0x1fffc } else { 0x1_8000 });
    write(0x4000_c004, if wdsel_resets { 0x01ff_ffff } else { 0 });
    write(0x4005_8004, u32::from(load));
    let ctrl = (1 << 30) | if pause_dbg { 0x0700_0000 } else { 1 << 24 };
    write(0x4005_8000, ctrl);
}

pub fn rp2040_watchdog_observation<T: DebugTarget>(soc: &T) -> (u32, u32) {
    let read = |addr| {
        let mut bytes = [0; 4];
        assert_eq!(soc.read_memory(addr, &mut bytes), 4);
        u32::from_le_bytes(bytes)
    };
    (read(0x4005_8000), read(0x4005_8008))
}

pub fn strategy<E: Clone + Debug + 'static>(
    ext: impl Strategy<Value = E> + 'static,
) -> impl Strategy<Value = (usize, Vec<Op<E>>)> {
    let run = prop_oneof![4 => (1u64..300).prop_map(Op::Run), 4 => (300u64..30_000).prop_map(Op::Run),
        3 => (1u64..30_000, prop::collection::vec(1u64..30_000, 1..4)).prop_map(|(n, cuts)| Op::RunSplit(n, cuts))];
    let other = prop_oneof![
        2 => (0u8..2, any::<u8>()).prop_map(|(port, byte)| Op::PushUartRx { port, byte }),
        4 => (0u8..2, prop::collection::vec(any::<u8>(), 1..4)).prop_map(|(port, bytes)| Op::PushUartRxPaced { port, bytes }),
        5 => (0u16..256).prop_map(Op::RunPastRxDue),
        2 => Just(Op::PollRtt),
        1 => (0u8..2, prop::option::of(prop_oneof![Just(9600u32), Just(115200u32)])).prop_map(|(port, baud)| Op::SetBaudOverride { port, baud }),
        1 => (0usize..8).prop_map(Op::Reload),
        3 => ext.prop_map(Op::Ext),
    ];
    (
        0usize..9,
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
        .prop_map(|(start, ops)| {
            let mut expanded = Vec::with_capacity(ops.len() * 2);
            for op in ops {
                let paced = matches!(op, Op::PushUartRxPaced { .. });
                expanded.push(op);
                if paced {
                    expanded.push(Op::RunPastRxDue(64));
                }
            }
            (start, expanded)
        })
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
    pub uart_tx: Vec<Vec<(u64, Vec<u8>)>>,
    pub rtt: Vec<(u64, Vec<u8>, bool)>,
}

pub fn require_firmware_or_skip(message: &str) {
    crate::toolchain::require_toolchain_or_skip(message);
}

fn poll_rtt<B: BoardSystem>(
    b: &mut B,
    poller: &mut Option<RttPoller>,
    events: &mut Vec<(u64, Vec<u8>, bool)>,
) {
    let tick = b.current_tick().0;
    if let Some(cap) = b.rtt_capability() {
        let p = poller.get_or_insert_with(|| {
            RttPoller::with_config(RttPollerConfig {
                symbol_addr: None,
                sram_base: cap.scan_range.sram_base,
                sram_size: cap.scan_range.sram_size,
            })
        });
        if let Some((bytes, flag)) = p.poll(cap.memory) {
            events.push((tick, bytes, flag));
        }
    }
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
    tx: &mut [Vec<(u64, Vec<u8>)>],
    accepts: &[UartRxAccept],
    rtt: &[(u64, Vec<u8>, bool)],
) -> String {
    let tick = b.current_tick().0;
    for port in 0..ports {
        let bytes = b.drain_uart_tx(port);
        tx[usize::from(port)].push((tick, bytes));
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
            (tx, accepts, rtt),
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
    let mut fast_accepts = Vec::new();
    let mut ref_accepts = Vec::new();
    let mut fast_due = Vec::new();
    let mut ref_due = Vec::new();
    let mut fast_rtt = Vec::new();
    let mut ref_rtt = Vec::new();
    let mut fast_poller = None;
    let mut ref_poller = None;
    let mut fast_breaks = Vec::new();
    let mut ref_breaks = Vec::new();
    let mut compare = |fast: &mut B,
                       reference: &mut B,
                       what: &str,
                       fast_accepts: &[UartRxAccept],
                       ref_accepts: &[UartRxAccept],
                       fast_rtt: &[(u64, Vec<u8>, bool)],
                       ref_rtt: &[(u64, Vec<u8>, bool)]| {
        let a = observe(
            fast,
            cfg.ports,
            &cfg.probes,
            cfg.extra,
            &mut fast_tx,
            fast_accepts,
            fast_rtt,
        );
        let b = observe(
            reference,
            cfg.ports,
            &cfg.probes,
            cfg.extra,
            &mut ref_tx,
            ref_accepts,
            ref_rtt,
        );
        assert_eq!(
            a,
            b,
            "{what}, seed {}, start firmware {start_fw}, operations: {ops:#?}",
            seed_description()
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
                    &fast_accepts,
                    &ref_accepts,
                    &fast_rtt,
                    &ref_rtt,
                );
            }
            continue;
        }
        for (b, is_fast, breaks, accepts, due, poller, rtt) in [
            (
                &mut fast,
                true,
                &mut fast_breaks,
                &mut fast_accepts,
                &mut fast_due,
                &mut fast_poller,
                &mut fast_rtt,
            ),
            (
                &mut reference,
                false,
                &mut ref_breaks,
                &mut ref_accepts,
                &mut ref_due,
                &mut ref_poller,
                &mut ref_rtt,
            ),
        ] {
            match op {
                Op::Run(n) => advance(b, *n, is_fast, cfg.reference_step),
                Op::RunSplit(..) => unreachable!("handled above"),
                Op::PushUartRx { port, byte } => b.push_uart_rx(*port, *byte),
                Op::PushUartRxPaced { port, bytes } => {
                    for &byte in bytes {
                        let result = b.push_uart_rx_paced(*port, byte);
                        if let UartRxAccept::Accepted { due_tick: Some(t) } = result {
                            due.push(t);
                        }
                        accepts.push(result);
                    }
                }
                Op::RunPastRxDue(offset) => {
                    let now = b.current_tick().0;
                    due.retain(|&t| t >= now);
                    let limit = due.iter().copied().min().unwrap_or(now);
                    advance_to(
                        b,
                        Tick(limit.saturating_add(u64::from(*offset))),
                        is_fast,
                        cfg.reference_step,
                    );
                    due.retain(|&t| t >= b.current_tick().0);
                }
                Op::PollRtt => poll_rtt(b, poller, rtt),
                Op::SetBaudOverride { port, baud } => b.set_uart_rx_baud_override(*port, *baud),
                Op::Reload(which) => {
                    b.load_firmware(&cfg.firmware[which % cfg.firmware.len()])
                        .expect("reload firmware");
                    breaks.clear();
                    accepts.clear();
                    due.clear();
                    *poller = None;
                }
                Op::Ext(ext) => (cfg.extension)(b, ext, breaks, is_fast),
            }
        }
        assert_eq!(
            fast_due,
            ref_due,
            "paced RX due ticks, seed {}, op {index}, operations: {ops:#?}",
            seed_description()
        );
        compare(
            &mut fast,
            &mut reference,
            &format!("op index {index}"),
            &fast_accepts,
            &ref_accepts,
            &fast_rtt,
            &ref_rtt,
        );
    }
    for &(start, end) in &cfg.final_ranges {
        for addr in (start..end).step_by(4) {
            assert_eq!(
                fast.read_memory(addr, MemWidth::U32),
                reference.read_memory(addr, MemWidth::U32),
                "final memory at {addr:#x}, seed {}, start firmware {start_fw}, operations: {ops:#?}",
                seed_description()
            );
        }
    }
    ResultBoards {
        fast,
        reference,
        uart_tx: fast_tx,
        rtt: fast_rtt,
    }
}

const DEFAULT_SEED: u64 = 0x5eed_2040_2350;

fn seed_description() -> String {
    std::env::var("PROPTEST_RNG_SEED").unwrap_or_else(|_| DEFAULT_SEED.to_string())
}

pub fn proptest_config() -> ProptestConfig {
    ProptestConfig {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(20),
        failure_persistence: None,
        rng_seed: std::env::var("PROPTEST_RNG_SEED")
            .ok()
            .map_or(proptest::test_runner::RngSeed::Fixed(DEFAULT_SEED), |_| {
                ProptestConfig::default().rng_seed
            }),
        ..ProptestConfig::default()
    }
}
