use mimop_core::state::SaveState;
use mimop_pico2::Pico2System;
use mimop_testkit::board_diff::{self, Config, Op};
use proptest::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

const STACK_TOP: u64 = 0x2008_1f00;
const SRAM_END: u64 = 0x2008_2000;

#[derive(Clone, Debug)]
enum Ext {
    WriteSram(u8),
    SaveRestore,
}

fn ext(b: &mut Pico2System, op: &Ext, _: &mut Vec<mimop_core::debug::BreakpointId>, fast: bool) {
    match *op {
        Ext::WriteSram(v) => {
            if let Some(cap) = b.rtt_capability() {
                cap.memory.write_memory(0x2000_0100, &[v]);
            }
        }
        Ext::SaveRestore if fast => {
            let bytes = b.save_state().expect("save state");
            // Profile counters are diagnostics outside the saved state; the
            // harness carries them so the `profile` build's equality still holds.
            let profile = b.soc().profile.clone();
            b.restore_state(&bytes).expect("restore state");
            b.soc_mut().profile = profile;
        }
        Ext::SaveRestore => {}
    }
}

use mimop_core::board::BoardSystem;

fn config() -> Option<Config<Pico2System, Ext>> {
    let dir = env!("CARGO_MANIFEST_DIR");
    let files = [
        mimop_testkit::firmware::build_m33_asm(dir, "blink_sio")?,
        mimop_testkit::firmware::build_m33_c(dir, "arith_loop")?,
        mimop_testkit::firmware::build_m33_asm(dir, "uart_hi")?,
        mimop_testkit::firmware::build_m33_c(dir, "pio_uart_tx")?,
        mimop_testkit::firmware::build_m33_asm(dir, "dualcore_idle")?,
        mimop_testkit::firmware::build_m33_c(dir, "dma_memcpy_loop")?,
        mimop_testkit::firmware::build_m33_c(dir, "dma_uart_tx_loop")?,
        mimop_testkit::firmware::build_m33_asm(dir, "rtt_counter")?,
        mimop_testkit::firmware::build_m33_asm(dir, "uart_echo")?,
    ];
    Some(Config {
        make: Pico2System::new,
        firmware: files.to_vec(),
        ports: 2,
        probes: (0x2000_0100..0x2000_0120)
            .chain(STACK_TOP..STACK_TOP + 0x100)
            .collect(),
        final_ranges: vec![(0x2000_0000, SRAM_END)],
        extension: ext,
        extra: |board| {
            let mut recorder = mimop_rp2350::snapshot::SnapshotRecorder::new();
            recorder.capture(board.soc(), "peripherals");
            let snapshot = &recorder.all()[0];
            format!("{:?} {:?}", snapshot.dma, snapshot.pio)
        },
        reference_step: board_diff::board_step,
    })
}

#[test]
fn public_api_sequences() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("M33 toolchain unavailable");
        return;
    };
    let mut runner = proptest::test_runner::TestRunner::new(board_diff::proptest_config());
    let covered = AtomicU64::new(0);
    let ticks = AtomicU64::new(0);
    let cases = AtomicU64::new(0);
    runner
        .run(
            &board_diff::strategy(prop_oneof![
                any::<u8>().prop_map(Ext::WriteSram),
                Just(Ext::SaveRestore)
            ]),
            |(start_fw, mut ops)| {
                ops.insert(0, Op::Run(1_000));
                ticks.fetch_add(
                    ops.iter()
                        .map(|op| match op {
                            Op::Run(n) | Op::RunSplit(n, _) => *n,
                            _ => 0,
                        })
                        .sum::<u64>(),
                    Ordering::Relaxed,
                );
                cases.fetch_add(1, Ordering::Relaxed);
                let r = board_diff::replay(&cfg, start_fw, &ops);
                covered.fetch_add(
                    u64::from(r.fast.soc().batched_ticks() + r.fast.soc().fused_ticks() > 0),
                    Ordering::Relaxed,
                );
                Ok(())
            },
        )
        .unwrap();
    eprintln!(
        "mean requested ticks/case={}",
        ticks.load(Ordering::Relaxed) / cases.load(Ordering::Relaxed)
    );
    let hits = covered.load(Ordering::Relaxed);
    let total = cases.load(Ordering::Relaxed);
    eprintln!("fast-path cases={hits}/{total}");
    assert!(
        hits * 2 >= total,
        "fast-path coverage {hits}/{total} below 50%"
    );
}

#[test]
fn fast_path_is_exercised() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("M33 toolchain unavailable");
        return;
    };
    let r = board_diff::replay(&cfg, 0, &[Op::Run(10_000)]);
    let f = r.fast.soc();
    let s = r.reference.soc();
    eprintln!(
        "pico2 batched={} fused={} poll_ff={} dual={}",
        f.batched_ticks(),
        f.fused_ticks(),
        f.poll_ff_ticks(),
        f.fused_dual_ticks()
    );
    assert!(f.batched_ticks() > 0);
    assert!(f.fused_ticks() > 0);
    assert_eq!(
        (
            s.batched_ticks(),
            s.fused_ticks(),
            s.poll_ff_ticks(),
            s.fused_dual_ticks()
        ),
        (0, 0, 0, 0)
    );
}

#[test]
fn pio_and_dual_paths() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("rp-pico2 firmware toolchain unavailable");
        return;
    };
    for start in [3, 4] {
        let r = board_diff::replay(
            &cfg,
            start,
            &[
                Op::RunSplit(2_000, vec![123, 432, 1_234]),
                Op::PushUartRx {
                    port: 0,
                    byte: b'Q',
                },
                Op::Ext(Ext::WriteSram(0x5a)),
                Op::Run(2_000),
            ],
        );
        let f = r.fast.soc();
        let s = r.reference.soc();
        eprintln!(
            "rp-pico2 fw={start} batched={} fused={} poll_ff={} dual={}",
            f.batched_ticks(),
            f.fused_ticks(),
            f.poll_ff_ticks(),
            f.fused_dual_ticks()
        );
        assert_eq!(
            (
                s.batched_ticks(),
                s.fused_ticks(),
                s.poll_ff_ticks(),
                s.fused_dual_ticks()
            ),
            (0, 0, 0, 0)
        );
        if start == 3 {
            assert!(f.poll_ff_ticks() > 0);
        } else {
            assert!(f.fused_dual_ticks() > 0);
            assert!(f.batched_ticks() > 0);
        }
    }
}

#[test]
fn rtt_write_and_reload_sequence() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("M33 toolchain unavailable");
        return;
    };
    board_diff::replay(
        &cfg,
        0,
        &[
            Op::Run(200),
            Op::Ext(Ext::WriteSram(0xa5)),
            Op::Run(1),
            Op::RunSplit(300, vec![1, 97]),
            Op::Reload(2),
            Op::Run(200),
        ],
    );
}

#[test]
fn dma_active_paths() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("M33 toolchain unavailable");
        return;
    };
    let r = board_diff::replay(
        &cfg,
        5,
        &[Op::RunSplit(300_000, vec![3_000, 10_000, 40_000])],
    );
    assert!(r.fast.soc().fused_ticks() > 100_000);
    assert_eq!(
        (
            r.reference.soc().batched_ticks(),
            r.reference.soc().fused_ticks(),
            r.reference.soc().poll_ff_ticks(),
            r.reference.soc().fused_dual_ticks(),
        ),
        (0, 0, 0, 0)
    );
    let dma: serde_json::Value =
        serde_json::from_str(&mimop_rp2350::snapshot::dma_snapshot_json(r.fast.soc())).unwrap();
    assert_eq!(dma["channels"][0]["busy"], true);
    // UART DR writes escape the inline-DMA window; there is no escape counter.
    let uart = board_diff::replay(
        &cfg,
        6,
        &[Op::RunSplit(60_000, vec![3_000, 10_000, 40_000])],
    );
    assert!(uart.uart_tx[0].iter().any(|(_, bytes)| !bytes.is_empty()));
}

#[test]
fn rtt_polls_across_slices() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("M33 toolchain unavailable");
        return;
    };
    let r = board_diff::replay(
        &cfg,
        7,
        &[
            Op::RunSplit(4_000, vec![500, 1_500]),
            Op::PollRtt,
            Op::RunSplit(4_000, vec![200, 2_000]),
            Op::PollRtt,
        ],
    );
    assert!(r.rtt.iter().any(|(_, bytes, _)| !bytes.is_empty()));
}

#[test]
fn uart_echo_immediate_and_paced() {
    // Pico 2 exposes neither DebugTarget nor public GPIO input / BOOTSEL APIs.
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("M33 toolchain unavailable");
        return;
    };
    let r = board_diff::replay(
        &cfg,
        8,
        &[
            Op::Run(1_000),
            Op::PushUartRx {
                port: 0,
                byte: b'A',
            },
            Op::Run(100),
            Op::PushUartRxPaced {
                port: 0,
                bytes: vec![b'B'],
            },
            Op::RunPastRxDue(200),
            // Both echoed 8N1 frames need time to clear the PL011 shift
            // register before the board's completed-byte drain sees them.
            Op::Run(30_000),
        ],
    );
    let bytes: Vec<u8> = r.uart_tx[0]
        .iter()
        .flat_map(|(_, bytes)| bytes.iter().copied())
        .collect();
    assert!(bytes.contains(&b'A') && bytes.contains(&b'B'));
}

#[test]
fn every_firmware_starts_from_reset() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("rp-pico2 firmware toolchain unavailable");
        return;
    };
    for start in 0..cfg.firmware.len() {
        board_diff::replay(&cfg, start, &[Op::Run(1_000)]);
    }
}
