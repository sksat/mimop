use essiun_core::assert_dsl::MemWidth;
use essiun_core::board::BoardSystem;
use essiun_core::board_io::BoardInput;
use essiun_core::debug::{BreakpointId, DebugTarget};
use essiun_core::state::SaveState;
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
    Halt(u8),
    Step(u8),
    Resume(u8),
    WriteReg {
        core: u8,
        reg: u8,
        value: u32,
    },
    WriteMem(u8),
    WriteMemAtPc {
        core: u8,
        byte: u8,
    },
    Break,
    ClearBreak,
    /// Both sides use DebugTarget::run_until_stop, which steps with step_one;
    /// this checks slice splitting of the debugger loop, not the fast path.
    DebugContinue(u64),
    Reset,
    RunPin,
    ArmWatchdog {
        load: u16,
        pause_dbg: bool,
        wdsel_resets: bool,
    },
    TriggerWatchdog,
    SaveRestore,
}

fn ext(b: &mut PicoSystem, op: &Ext, breaks: &mut Vec<BreakpointId>, fast: bool) {
    match *op {
        Ext::Bootsel(v) => b.set_bootsel(v),
        Ext::Gpio(v) => b.set_gpio_input(v),
        Ext::Halt(core) => b.soc_mut().halt(core),
        Ext::Step(core) => {
            b.soc_mut().single_step(core);
        }
        Ext::Resume(core) => b.soc_mut().resume(core),
        Ext::WriteReg { core, reg, value } => {
            b.soc_mut().write_register(core, u16::from(reg), value);
        }
        Ext::WriteMem(v) => {
            b.soc_mut().write_memory(0x2000_0100, &[v]);
        }
        Ext::WriteMemAtPc { core, byte } => {
            let pc = b.soc().read_register(core, 15).expect("core PC");
            b.soc_mut().write_memory(pc, &[byte]);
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
        Ext::RunPin => b.reset().unwrap(),
        Ext::ArmWatchdog {
            load,
            pause_dbg,
            wdsel_resets,
        } => {
            board_diff::arm_rp2040_watchdog(b.soc_mut(), load, pause_dbg, wdsel_resets);
        }
        Ext::TriggerWatchdog => {
            assert_eq!(
                b.soc_mut()
                    .write_memory(0x4005_8000, &(1u32 << 31).to_le_bytes()),
                4
            );
        }
        Ext::SaveRestore => {
            // Both sides restore: the decode cache comes back cold, which the
            // `profile` build's bus-read counters see, so an uninterrupted
            // reference would differ in counters alone. The SoC `state_restore`
            // suite pins continuation against an uninterrupted run. Debugger
            // state is host-side and not saved, so the breakpoint IDs go too.
            breaks.clear();
            let bytes = b.save_state().unwrap();
            let mut fresh = PicoSystem::new();
            fresh.restore_state(&bytes).unwrap();
            // Profile counters are diagnostics outside the saved state.
            fresh.soc_mut().profile = b.soc().profile.clone();
            *b = fresh;
        }
    }
}

fn extra(b: &PicoSystem) -> String {
    format!(
        "{:?}",
        (
            b.bootsel_pressed(),
            DebugTarget::is_halted(b.soc(), 0),
            DebugTarget::is_halted(b.soc(), 1),
            (0..16)
                .map(|n| b.soc().read_register(1, n))
                .collect::<Vec<_>>(),
            b.read_memory(0x4003_4018, MemWidth::U32), // UART0 FR, side-effect-free
            b.read_memory(0x4003_4000, MemWidth::U32), // UART0 DR debugger peek
            board_diff::rp2040_watchdog_observation(b.soc()),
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
        essiun_testkit::firmware::build_c(dir, "dma_memcpy_loop")?,
        essiun_testkit::firmware::build_c(dir, "dma_uart_tx_loop")?,
        essiun_testkit::firmware::build_asm(dir, "rtt_counter")?,
        essiun_testkit::firmware::build_asm(dir, "uart_rx_irq")?,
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
        (0u8..2).prop_map(Ext::Halt),
        (0u8..2).prop_map(Ext::Step),
        (0u8..2).prop_map(Ext::Resume),
        (0u8..2, 0u8..13, any::<u32>()).prop_map(|(core, reg, value)| Ext::WriteReg {
            core,
            reg,
            value
        }),
        any::<u8>().prop_map(Ext::WriteMem),
        (0u8..2, any::<u8>()).prop_map(|(core, byte)| Ext::WriteMemAtPc { core, byte }),
        Just(Ext::Break),
        Just(Ext::ClearBreak),
        Just(Ext::Reset),
        Just(Ext::RunPin),
        (1u16..3000, any::<bool>(), any::<bool>()).prop_map(|(load, pause_dbg, wdsel_resets)| {
            Ext::ArmWatchdog {
                load,
                pause_dbg,
                wdsel_resets,
            }
        }),
        Just(Ext::TriggerWatchdog),
        Just(Ext::SaveRestore),
        (1u64..5_000).prop_map(Ext::DebugContinue),
    ]
}

#[test]
fn public_api_sequences() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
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
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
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
fn watchdog_and_run_pin_public_api_match() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
        return;
    };
    board_diff::replay(
        &cfg,
        1,
        &[
            Op::Run(1_000),
            Op::Ext(Ext::ArmWatchdog {
                load: 32,
                pause_dbg: true,
                wdsel_resets: true,
            }),
            Op::RunSplit(3_000, vec![31, 707]),
            Op::Ext(Ext::RunPin),
            Op::Ext(Ext::ArmWatchdog {
                load: 20,
                pause_dbg: false,
                wdsel_resets: false,
            }),
            Op::Ext(Ext::TriggerWatchdog),
            Op::Run(10),
        ],
    );
}

#[test]
fn pio_and_dual_paths() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("rp-pico firmware toolchain unavailable");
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
        board_diff::require_firmware_or_skip("rp-pico firmware toolchain unavailable");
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
        (
            r.reference.soc().batched_ticks(),
            r.reference.soc().fused_ticks(),
            r.reference.soc().poll_ff_ticks(),
            r.reference.soc().fused_dual_ticks(),
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(
        essiun_core::board::BoardSystem::current_tick(&r.fast),
        essiun_core::board::BoardSystem::current_tick(&r.reference)
    );

    let halted = board_diff::replay(
        &cfg,
        1,
        &[
            Op::RunSplit(2_000, vec![127, 999]),
            Op::Ext(Ext::Halt(0)),
            Op::RunSplit(2_000, vec![31, 877]),
        ],
    );
    assert!(DebugTarget::is_halted(halted.fast.soc(), 0));
    assert!(DebugTarget::is_halted(halted.reference.soc(), 0));
    assert_eq!(
        (
            halted.reference.soc().batched_ticks(),
            halted.reference.soc().fused_ticks(),
            halted.reference.soc().poll_ff_ticks(),
            halted.reference.soc().fused_dual_ticks(),
        ),
        (0, 0, 0, 0)
    );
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
            Op::Ext(Ext::Step(0)),
            Op::Ext(Ext::Resume(0)),
            Op::RunSplit(2_000, vec![13, 911]),
            Op::Ext(Ext::Halt(0)),
            Op::RunSplit(2_000, vec![31, 877]),
            Op::Ext(Ext::Step(0)),
            Op::Ext(Ext::Resume(0)),
            Op::Run(2_000),
        ],
    );
    assert_eq!(
        essiun_core::board::BoardSystem::current_tick(&r.fast),
        essiun_core::board::BoardSystem::current_tick(&r.reference)
    );
    assert_eq!(
        (
            r.reference.soc().batched_ticks(),
            r.reference.soc().fused_ticks(),
            r.reference.soc().poll_ff_ticks(),
            r.reference.soc().fused_dual_ticks(),
        ),
        (0, 0, 0, 0)
    );
}

#[test]
fn paced_rx_due_echo() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
        return;
    };
    for offset in [1, 8, 32, 64] {
        let r = board_diff::replay(
            &cfg,
            8,
            &[
                Op::Run(1_000),
                Op::PushUartRxPaced {
                    port: 0,
                    bytes: vec![b'Z', b'Q'],
                },
                Op::RunPastRxDue(offset),
            ],
        );
        assert!(r.fast.soc().batched_ticks() > 0);
        // UART0_IRQ is routed, so the fixture's ISR pops each byte and logs
        // it at 0x20001004. Shortly after the due tick the byte may still be
        // in the FIFO or already popped but not yet logged; both paths must
        // agree exactly, and the ISR must have logged it a few dozen ticks on.
        let observe = |board: &PicoSystem| {
            (
                board.read_memory(0x4003_4018, MemWidth::U32),
                board.read_memory(0x4003_4000, MemWidth::U32),
                board.read_memory(0x2000_1000, MemWidth::U32),
                board.read_memory(0x2000_1004, MemWidth::U32),
            )
        };
        assert_eq!(observe(&r.fast), observe(&r.reference), "due + {offset}");
        let (_, _, count, logged) = observe(&r.reference);
        if offset >= 32 {
            assert!(
                count.unwrap() >= 1 && logged == Some(u64::from(b'Z')),
                "UART0_IRQ did not log the byte by due + {offset}"
            );
        }
    }
}

#[test]
fn dma_active_paths() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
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
    assert!(r.fast.soc().dma.has_active_channels());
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
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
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
fn rtt_reader_resumes_after_run_pin_reset() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
        return;
    };
    let replay = board_diff::replay(
        &cfg,
        7,
        &[
            Op::Run(4_000),
            Op::PollRtt,
            Op::Ext(Ext::RunPin),
            Op::Run(4_000),
            Op::PollRtt,
        ],
    );
    assert_eq!(replay.rtt.len(), 2);
    assert!(!replay.rtt[1].1.is_empty());
}

#[test]
#[ignore = "not a fast/reference divergence: breakpoints are honoured only by DebugTarget::run_until_stop; BoardSystem::step_one and run_until both run past them (open design question for web-UI breakpoints)"]
fn board_run_until_breakpoint_gap() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("rp-pico firmware toolchain unavailable");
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
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
        return;
    };
    board_diff::replay(
        &cfg,
        0,
        &[
            Op::Run(200),
            Op::Ext(Ext::Halt(0)),
            Op::Ext(Ext::WriteMem(0xa5)),
            Op::Ext(Ext::WriteReg {
                core: 0,
                reg: 0,
                value: 7,
            }),
            Op::Ext(Ext::Step(0)),
            Op::Ext(Ext::Break),
            Op::Ext(Ext::ClearBreak),
            Op::Ext(Ext::Resume(0)),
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
        board_diff::require_firmware_or_skip("rp-pico firmware toolchain unavailable");
        return;
    };
    for start in 0..cfg.firmware.len() {
        board_diff::replay(&cfg, start, &[Op::Run(1_000)]);
    }
}
