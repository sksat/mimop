use mimop_components::gpio::component::ComponentType;
use mimop_components::gpio::graph::{ComponentInstance, Connection, GpioWiring};
use mimop_core::board_io::BoardInput;
use mimop_core::debug::DebugTarget;
use mimop_testkit::board_diff::{self, Config, Op};
use mimop_xiao_rp2040::XiaoRp2040System;
use proptest::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

const STACK_TOP: u64 = 0x2004_1f00;
const SRAM_END: u64 = 0x2004_2000;

#[derive(Clone, Debug)]
enum Ext {
    Load,
    Press,
    Release,
    Unload,
    Bootsel(bool),
    RunPin,
    ArmWatchdog {
        load: u16,
        pause_dbg: bool,
        wdsel_resets: bool,
    },
    TriggerWatchdog,
}

fn graph() -> GpioWiring {
    GpioWiring {
        components: vec![
            ComponentInstance {
                component_type: ComponentType::Led,
                label: "LED".into(),
            },
            ComponentInstance {
                component_type: ComponentType::PushButton,
                label: "BTN".into(),
            },
        ],
        connections: vec![
            Connection {
                gpio: 25,
                component_index: 0,
                port: "anode".into(),
            },
            Connection {
                gpio: 0,
                component_index: 1,
                port: "out".into(),
            },
        ],
    }
}

fn ext(b: &mut XiaoRp2040System, op: &Ext, _: &mut Vec<mimop_core::debug::BreakpointId>, _: bool) {
    match *op {
        Ext::Load => {
            b.load_components(&graph()).unwrap();
        }
        Ext::Press => {
            if b.components().is_some() {
                b.press_button(1).unwrap();
            }
        }
        Ext::Release => {
            if b.components().is_some() {
                b.release_button(1).unwrap();
            }
        }
        Ext::Unload => b.unload_components(),
        Ext::Bootsel(v) => b.set_bootsel(v),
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
    }
}

fn extra(b: &XiaoRp2040System) -> String {
    format!(
        "{:?}",
        (
            b.bootsel_pressed(),
            b.components()
                .map(|c| (c.led_on(0).unwrap(), format!("{:?}", c.component_state(1)))),
            board_diff::rp2040_watchdog_observation(b.soc())
        )
    )
}

fn config() -> Option<Config<XiaoRp2040System, Ext>> {
    let dir = env!("CARGO_MANIFEST_DIR");
    let files = [
        mimop_testkit::firmware::build_asm(dir, "blink_simple")?,
        mimop_testkit::firmware::build_c(dir, "arith_loop")?,
        mimop_testkit::firmware::build_c(dir, "uart_dual_echo")?,
    ];
    Some(Config {
        make: XiaoRp2040System::new,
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

#[test]
fn public_api_sequences() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("ARM toolchain unavailable");
        return;
    };
    let ext = prop_oneof![
        Just(Ext::Load),
        Just(Ext::Press),
        Just(Ext::Release),
        Just(Ext::Unload),
        any::<bool>().prop_map(Ext::Bootsel),
        Just(Ext::RunPin),
        (1u16..3000, any::<bool>(), any::<bool>()).prop_map(|(load, pause_dbg, wdsel_resets)| {
            Ext::ArmWatchdog {
                load,
                pause_dbg,
                wdsel_resets,
            }
        }),
        Just(Ext::TriggerWatchdog)
    ];
    let mut runner = proptest::test_runner::TestRunner::new(board_diff::proptest_config());
    let covered = AtomicU64::new(0);
    let ticks = AtomicU64::new(0);
    let cases = AtomicU64::new(0);
    runner
        .run(&board_diff::strategy(ext), |(start_fw, mut ops)| {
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
        })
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
    let r = board_diff::replay(
        &cfg,
        0,
        &[
            Op::Run(10_000),
            Op::Ext(Ext::Load),
            Op::Run(50),
            Op::Ext(Ext::Press),
            Op::Run(50),
            Op::Ext(Ext::Release),
            Op::Ext(Ext::Unload),
            Op::Run(100),
        ],
    );
    let f = r.fast.soc();
    let s = r.reference.soc();
    eprintln!(
        "xiao batched={} fused={} poll_ff={} dual={}",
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
fn every_firmware_starts_from_reset() {
    let Some(cfg) = config() else {
        board_diff::require_firmware_or_skip("xiao-rp2040 firmware toolchain unavailable");
        return;
    };
    for start in 0..cfg.firmware.len() {
        board_diff::replay(&cfg, start, &[Op::Run(1_000)]);
    }
}
