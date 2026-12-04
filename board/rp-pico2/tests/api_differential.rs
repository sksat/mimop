use essiun_rp_pico2::Pico2System;
use essiun_testkit::board_diff::{self, Config, Op};
use proptest::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

const STACK_TOP: u64 = 0x2008_1f00;
const SRAM_END: u64 = 0x2008_2000;

#[derive(Clone, Debug)]
enum Ext {
    WriteSram(u8),
}

fn ext(b: &mut Pico2System, op: &Ext, _: &mut Vec<essiun_core::debug::BreakpointId>, _: bool) {
    let Ext::WriteSram(v) = *op;
    if let Some(cap) = b.rtt_capability() {
        cap.memory.write_memory(0x2000_0100, &[v]);
    }
}

use essiun_core::board::BoardSystem;

fn config() -> Option<Config<Pico2System, Ext>> {
    let dir = env!("CARGO_MANIFEST_DIR");
    let files = [
        essiun_testkit::firmware::build_m33_asm(dir, "blink_sio")?,
        essiun_testkit::firmware::build_m33_c(dir, "arith_loop")?,
        essiun_testkit::firmware::build_m33_asm(dir, "uart_hi")?,
        essiun_testkit::firmware::build_m33_c(dir, "pio_uart_tx")?,
        essiun_testkit::firmware::build_m33_asm(dir, "dualcore_idle")?,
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
        extra: |_| String::new(),
        reference_step: board_diff::board_step,
    })
}

#[test]
fn public_api_sequences() {
    let Some(cfg) = config() else {
        eprintln!("skipping: M33 toolchain unavailable");
        return;
    };
    let mut runner = proptest::test_runner::TestRunner::new(board_diff::proptest_config());
    let covered = AtomicU64::new(0);
    let ticks = AtomicU64::new(0);
    let cases = AtomicU64::new(0);
    runner
        .run(
            &board_diff::strategy(any::<u8>().prop_map(Ext::WriteSram)),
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
                    r.fast.soc().batched_ticks() + r.fast.soc().fused_ticks(),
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
    assert!(covered.load(Ordering::Relaxed) > 0);
}

#[test]
fn fast_path_is_exercised() {
    let Some(cfg) = config() else {
        eprintln!("skipping: M33 toolchain unavailable");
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
        eprintln!("skipping: M33 toolchain unavailable");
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
fn every_firmware_starts_from_reset() {
    let Some(cfg) = config() else {
        return;
    };
    for start in 0..cfg.firmware.len() {
        board_diff::replay(&cfg, start, &[Op::Run(1_000)]);
    }
}
