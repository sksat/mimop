use essiun_core::debug::{BreakpointId, DebugTarget};
use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;
use essiun_testkit::board_diff::{self, Config, Op};
use proptest::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

const STACK_TOP: u64 = 0x2004_1f00;
const SRAM_END: u64 = 0x2004_2000;

#[derive(Clone, Debug)]
enum Ext {
    Bootsel(bool),
    Gpio(u32),
    Halt,
    Step,
    Resume,
    WriteReg(u32),
    WriteMem(u8),
    Break,
    ClearBreak,
    DebugContinue(u64),
    Reset,
}

fn ext(b: &mut PicoSystem, op: &Ext, breaks: &mut Vec<BreakpointId>, fast: bool) {
    match *op {
        Ext::Bootsel(v) => b.set_bootsel(v),
        Ext::Gpio(v) => b.set_gpio_input(v),
        Ext::Halt => b.soc_mut().halt(0),
        Ext::Step => {
            b.soc_mut().single_step(0);
        }
        Ext::Resume => b.soc_mut().resume(0),
        Ext::WriteReg(v) => {
            b.soc_mut().write_register(0, 0, v);
        }
        Ext::WriteMem(v) => {
            b.soc_mut().write_memory(0x2000_0100, &[v]);
        }
        Ext::Break => {
            let pc = b.soc().read_register(0, 15).expect("core 0 PC");
            if let Some(id) = b.soc_mut().set_breakpoint(pc) {
                breaks.push(id);
            }
        }
        Ext::ClearBreak => {
            for id in breaks.drain(..) {
                assert!(b.soc_mut().clear_breakpoint(id));
            }
        }
        Ext::DebugContinue(n) => {
            let limit = Tick(b.soc().current_tick().0 + n);
            if fast {
                b.soc_mut().run_until_stop(limit);
            } else {
                while b.soc().current_tick() < limit && !DebugTarget::is_halted(b.soc(), 0) {
                    let next = Tick(b.soc().current_tick().0 + 1);
                    b.soc_mut().run_until_stop(next);
                }
            }
        }
        Ext::Reset => {
            b.soc_mut().reset();
            breaks.clear();
        }
    }
}

fn extra(b: &PicoSystem) -> String {
    format!(
        "{:?}",
        (
            b.bootsel_pressed(),
            DebugTarget::is_halted(b.soc(), 0),
            DebugTarget::is_halted(b.soc(), 1)
        )
    )
}

fn config() -> Option<Config<PicoSystem, Ext>> {
    let dir = env!("CARGO_MANIFEST_DIR");
    let files = [
        essiun_testkit::firmware::build_asm(dir, "blink_toggle")?,
        essiun_testkit::firmware::build_c(dir, "arith_loop")?,
        essiun_testkit::firmware::build_c(dir, "uart_dual_echo")?,
        essiun_testkit::firmware::build_c(dir, "pio_uart_tx")?,
        essiun_testkit::firmware::build_asm(dir, "dualcore_idle")?,
    ];
    Some(Config {
        make: PicoSystem::new,
        firmware: files.to_vec(),
        ports: 2,
        probes: (0x2000_0100..0x2000_0120)
            .chain(STACK_TOP..STACK_TOP + 0x100)
            .collect(),
        final_ranges: vec![(0x2000_0000, SRAM_END)],
        extension: ext,
        extra,
        reference_step: board_diff::board_step,
    })
}

fn ext_strategy() -> impl Strategy<Value = Ext> {
    prop_oneof![
        any::<bool>().prop_map(Ext::Bootsel),
        any::<u8>().prop_map(|v| Ext::Gpio(u32::from(v))),
        Just(Ext::Halt),
        Just(Ext::Step),
        Just(Ext::Resume),
        any::<u8>().prop_map(|v| Ext::WriteReg(u32::from(v))),
        any::<u8>().prop_map(Ext::WriteMem),
        Just(Ext::Break),
        Just(Ext::ClearBreak),
        Just(Ext::Reset),
        (1u64..5_000).prop_map(Ext::DebugContinue),
    ]
}

#[test]
fn public_api_sequences() {
    let Some(cfg) = config() else {
        eprintln!("skipping: ARM toolchain unavailable");
        return;
    };
    let mut runner = proptest::test_runner::TestRunner::new(board_diff::proptest_config());
    let covered = AtomicU64::new(0);
    let ticks = AtomicU64::new(0);
    let cases = AtomicU64::new(0);
    runner
        .run(
            &board_diff::strategy(ext_strategy()),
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
        eprintln!("skipping: ARM toolchain unavailable");
        return;
    };
    let r = board_diff::replay(&cfg, 0, &[Op::Run(10_000)]);
    let f = r.fast.soc();
    let s = r.reference.soc();
    eprintln!(
        "pico batched={} fused={} poll_ff={} dual={}",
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
                Op::Ext(Ext::WriteMem(0x5a)),
                Op::Run(2_000),
            ],
        );
        let f = r.fast.soc();
        let s = r.reference.soc();
        eprintln!(
            "rp-pico fw={start} batched={} fused={} poll_ff={} dual={}",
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
fn breakpoint_and_halt_across_slices() {
    let Some(cfg) = config() else {
        return;
    };
    let r = board_diff::replay(
        &cfg,
        1,
        &[
            Op::RunSplit(2_000, vec![127, 999]),
            Op::Ext(Ext::Break),
            Op::Ext(Ext::DebugContinue(2_000)),
        ],
    );
    assert!(DebugTarget::is_halted(r.fast.soc(), 0));
    assert!(DebugTarget::is_halted(r.reference.soc(), 0));
    assert_eq!(
        essiun_core::board::BoardSystem::current_tick(&r.fast),
        essiun_core::board::BoardSystem::current_tick(&r.reference)
    );

    let halted = board_diff::replay(
        &cfg,
        1,
        &[
            Op::RunSplit(2_000, vec![127, 999]),
            Op::Ext(Ext::Halt),
            Op::RunSplit(2_000, vec![31, 877]),
        ],
    );
    assert!(DebugTarget::is_halted(halted.fast.soc(), 0));
    assert!(DebugTarget::is_halted(halted.reference.soc(), 0));
    assert_eq!(
        essiun_core::board::BoardSystem::current_tick(&halted.fast),
        essiun_core::board::BoardSystem::current_tick(&halted.reference)
    );

    let r = board_diff::replay(
        &cfg,
        1,
        &[
            Op::RunSplit(2_000, vec![127, 999]),
            Op::Ext(Ext::Break),
            Op::Ext(Ext::DebugContinue(2_000)),
            Op::Ext(Ext::ClearBreak),
            Op::Ext(Ext::Step),
            Op::Ext(Ext::Resume),
            Op::RunSplit(2_000, vec![13, 911]),
            Op::Ext(Ext::Halt),
            Op::RunSplit(2_000, vec![31, 877]),
            Op::Ext(Ext::Step),
            Op::Ext(Ext::Resume),
            Op::Run(2_000),
        ],
    );
    assert_eq!(
        essiun_core::board::BoardSystem::current_tick(&r.fast),
        essiun_core::board::BoardSystem::current_tick(&r.reference)
    );
}

#[test]
#[ignore = "not a fast/reference divergence: breakpoints are honoured only by DebugTarget::run_until_stop; BoardSystem::step_one and run_until both run past them (open design question for web-UI breakpoints)"]
fn board_run_until_breakpoint_gap() {
    let Some(cfg) = config() else {
        return;
    };
    let r = board_diff::replay(
        &cfg,
        1,
        &[Op::Run(2_000), Op::Ext(Ext::Break), Op::Run(2_000)],
    );
    assert!(DebugTarget::is_halted(r.fast.soc(), 0));
    assert!(DebugTarget::is_halted(r.reference.soc(), 0));
}

#[test]
fn debugger_and_reload_sequence() {
    let Some(cfg) = config() else {
        eprintln!("skipping: ARM toolchain unavailable");
        return;
    };
    board_diff::replay(
        &cfg,
        0,
        &[
            Op::Run(200),
            Op::Ext(Ext::Halt),
            Op::Ext(Ext::WriteMem(0xa5)),
            Op::Ext(Ext::WriteReg(7)),
            Op::Ext(Ext::Step),
            Op::Ext(Ext::Break),
            Op::Ext(Ext::ClearBreak),
            Op::Ext(Ext::Resume),
            Op::RunSplit(100, vec![3, 17, 50]),
            Op::Ext(Ext::Reset),
            Op::Reload(2),
            Op::Run(300),
            Op::PushUartRx {
                port: 0,
                byte: b'A',
            },
            Op::PushUartRxPaced {
                port: 0,
                bytes: vec![b'B', b'C'],
            },
            Op::Run(1_000),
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
