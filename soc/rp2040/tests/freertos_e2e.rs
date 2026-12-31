//! FreeRTOS GCC ARM_CM0 integration on deterministic RP2040 virtual time.
use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_rp2040::system::Rp2040System;
use mimop_testkit::firmware::{M0Project, build_m0_project};
use mimop_testkit::firmware_pins::{KnownBuild, check};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const DONE_ADDR: u32 = 0x2004_1004;
const FAIL_ADDR: u32 = 0x2004_1000;
const IDLE_ADDR: u32 = 0x2004_1008;
const DONE_VALUE: u32 = 0x444f_4e45;
const LIMIT: u64 = 4_000_000;
const REPLAY_END: u64 = 2_500_000;
const KNOWN_BUILDS: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "d2f776ffabe962b5",
        toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
        values: &[
            ("done", 2_166_688),
            ("rtos_3", 414_696),
            ("rtos_4", 540_013),
            ("rtos_6", 789_696),
            ("rtos_7", 914_774),
            ("rtos_8", 1_040_013),
            ("rtos_9", 1_164_696),
            ("rtos_12", 1_540_069),
            ("rtos_16", 2_040_007),
        ],
    },
    KnownBuild {
        fingerprint: "9b47af172434965f",
        toolchain: "arm-none-eabi-gcc 13.2.1 (ubuntu-24.04 15:13.2.rel1-2, CI)",
        values: &[
            ("done", 2_166_503),
            ("rtos_3", 414_719),
            ("rtos_4", 540_045),
            ("rtos_6", 789_719),
            ("rtos_7", 914_794),
            ("rtos_8", 1_040_045),
            ("rtos_9", 1_164_719),
            ("rtos_12", 1_540_105),
            ("rtos_16", 2_040_040),
        ],
    },
    KnownBuild {
        fingerprint: "4ca27091c9b1ba00",
        toolchain: "arm-none-eabi-gcc 14.2.1 (ubuntu-26.04 15:14.2.rel1-1)",
        values: &[
            ("done", 2_166_428),
            ("rtos_3", 414_679),
            ("rtos_4", 539_993),
            ("rtos_6", 789_679),
            ("rtos_7", 914_754),
            ("rtos_8", 1_039_993),
            ("rtos_9", 1_164_679),
            ("rtos_12", 1_540_051),
            ("rtos_16", 2_039_987),
        ],
    },
];
static FIRMWARE: OnceLock<Option<Vec<u8>>> = OnceLock::new();

fn firmware() -> Option<&'static Vec<u8>> {
    FIRMWARE
        .get_or_init(|| {
            let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let dir = crate_dir.join("tests/firmware-freertos");
            let kernel = crate_dir.join("../../third_party/freertos-kernel");
            if !kernel.join("tasks.c").exists() {
                mimop_testkit::toolchain::require_toolchain_or_skip(
                    "FreeRTOS-Kernel submodule not initialised; run \
                     `git submodule update --init third_party/freertos-kernel`",
                );
                return None;
            }
            let sources = [
                dir.join("startup.s"),
                dir.join("main.c"),
                dir.join("uart.c"),
                dir.join("libc_min.c"),
                kernel.join("tasks.c"),
                kernel.join("list.c"),
                kernel.join("queue.c"),
                kernel.join("timers.c"),
                kernel.join("portable/GCC/ARM_CM0/port.c"),
                kernel.join("portable/GCC/ARM_CM0/portasm.c"),
                kernel.join("portable/MemMang/heap_4.c"),
            ];
            let refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
            let port = kernel.join("portable/GCC/ARM_CM0");
            let include = kernel.join("include");
            build_m0_project(&M0Project {
                sources: &refs,
                includes: &[&dir, &include, &port],
                defines: &[],
                linker_script: &dir.join("minimal.ld"),
            })
        })
        .as_ref()
}

#[test]
fn freertos_restore_continuations() {
    let Some(elf) = firmware() else { return };
    let start = std::time::Instant::now();
    for split in [300_000, 415_000, 789_000, 1_200_000, 2_170_000] {
        let make = || {
            let mut system = Rp2040System::new();
            system.load_elf(elf).unwrap();
            system
        };
        let mut reference = make();
        reference.run_until(Tick(split));
        let mut transcript = reference.periph.uart0.drain_tx();
        let bytes = reference.save_state().unwrap();
        let mut restored = Rp2040System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.save_state().unwrap(), bytes);
        let mut resumed_transcript = transcript.clone();
        let step_end = (split + 5_000).min(2_300_000);
        while restored.current_tick.0 < step_end && !restored.is_halted() {
            restored.step_one();
        }
        reference.run_until(Tick(step_end));
        transcript.extend(reference.periph.uart0.drain_tx());
        resumed_transcript.extend(restored.periph.uart0.drain_tx());
        reference.run_until(Tick(2_300_000));
        restored.run_until(Tick(2_300_000));
        transcript.extend(reference.periph.uart0.drain_tx());
        resumed_transcript.extend(restored.periph.uart0.drain_tx());
        assert_eq!(transcript, resumed_transcript, "UART at {split}");
        assert_eq!(
            reference.pin_levels(),
            restored.pin_levels(),
            "pins at {split}"
        );
        assert_eq!(
            reference.is_halted(),
            restored.is_halted(),
            "halt at {split}"
        );
        assert_eq!(
            reference.current_tick, restored.current_tick,
            "tick at {split}"
        );
        assert_eq!(
            reference.save_state().unwrap(),
            restored.save_state().unwrap(),
            "state at {split}"
        );
    }
    eprintln!("FreeRTOS RP2040 restore: {:.2?}", start.elapsed());
}

#[test]
fn freertos_demo() {
    let Some(elf) = firmware() else { return };
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("load FreeRTOS ELF");
    let mut slept = false;
    let mut transcript = Vec::new();
    while sys.current_tick.0 < LIMIT && sys.bus.sram().read32(DONE_ADDR) != Some(DONE_VALUE) {
        let next = (sys.current_tick.0 + 10_000).min(LIMIT);
        sys.run_until(Tick(next));
        slept |= sys.core0.is_sleeping();
        transcript.extend(sys.periph.uart0.drain_tx());
        assert!(
            !sys.is_halted(),
            "{}; UART={}",
            sys.debug_summary(),
            String::from_utf8_lossy(&transcript)
        );
        assert_eq!(
            sys.bus.sram().read32(FAIL_ADDR),
            Some(0),
            "UART={}",
            String::from_utf8_lossy(&transcript)
        );
    }
    transcript.extend(sys.periph.uart0.drain_tx());
    assert_eq!(
        sys.bus.sram().read32(DONE_ADDR),
        Some(DONE_VALUE),
        "timeout at {}; UART={}",
        sys.current_tick.0,
        String::from_utf8_lossy(&transcript)
    );
    sys.run_until(Tick(sys.current_tick.0 + 300_000));
    transcript.extend(sys.periph.uart0.drain_tx());
    assert!(!sys.is_halted(), "{}", sys.debug_summary());
    assert_eq!(sys.bus.sram().read32(FAIL_ADDR), Some(0));
    assert!(slept || sys.bus.sram().read32(IDLE_ADDR).unwrap_or(0) > 0);
    assert!(sys.batched_ticks() > 0);
    let actual = String::from_utf8(transcript).expect("ASCII UART");
    let expected = include_str!("firmware-freertos/expected/freertos_demo.txt");
    assert_eq!(actual, expected);
}

#[derive(Debug, PartialEq, Eq)]
struct Replay {
    events: Vec<(u64, u8)>,
    milestones: Vec<(u64, String, String, u32, u32, u32)>,
    done_tick: Option<u64>,
    slept: bool,
    batched: u64,
    tick_milestones: Vec<(u64, u32)>,
}

fn replay(elf: &[u8], batched: bool, stops: &[u64]) -> Replay {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("load FreeRTOS ELF");
    let mut result = Replay {
        events: Vec::new(),
        milestones: Vec::new(),
        done_tick: None,
        slept: false,
        batched: 0,
        tick_milestones: Vec::new(),
    };
    while sys.current_tick.0 < REPLAY_END {
        let now = sys.current_tick.0;
        let milestone = stops
            .iter()
            .copied()
            .find(|&t| t > now)
            .unwrap_or(REPLAY_END);
        if batched {
            let due = sys.periph.uart0.next_tx_due(now).unwrap_or(now + 5_000);
            let target = (now + 5_000)
                .min(due.max(now + 1))
                .min(milestone)
                .min(REPLAY_END);
            sys.run_until(Tick(target));
        } else {
            sys.step_one();
        }
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
        let tick = sys.current_tick.0;
        result.slept |= sys.core0.is_sleeping();
        if !batched {
            let count = sys.bus.sram().read32(0x2004_1010).unwrap_or(0) as usize;
            if count > result.tick_milestones.len() {
                assert_eq!(count, result.tick_milestones.len() + 1);
                let rtos_tick = sys
                    .bus
                    .sram()
                    .read32(0x2004_1014 + (count as u32 - 1) * 4)
                    .unwrap();
                result.tick_milestones.push((tick, rtos_tick));
            }
        }
        for byte in sys.periph.uart0.drain_tx() {
            result.events.push((tick, byte));
        }
        if result.done_tick.is_none() && sys.bus.sram().read32(DONE_ADDR) == Some(DONE_VALUE) {
            result.done_tick = Some(tick);
        }
        if stops.contains(&tick) {
            result.milestones.push((
                tick,
                format!("{:?}", sys.core0.cpu),
                format!("{:?}", sys.core0.scs),
                sys.bus.sram().read32(DONE_ADDR).unwrap_or(0),
                sys.bus.sram().read32(FAIL_ADDR).unwrap_or(0),
                sys.bus.sram().read32(IDLE_ADDR).unwrap_or(0),
            ));
        }
    }
    result.batched = sys.batched_ticks();
    result
}

#[test]
fn free_rtos_step_and_batch_agree_at_uart_events_and_tick_boundaries() {
    let Some(elf) = firmware() else { return };
    let discovery = replay(elf, false, &[]);
    let done = discovery.done_tick.expect("DONE marker");
    let mut stops: Vec<_> = discovery
        .tick_milestones
        .iter()
        .map(|&(tick, _)| tick)
        .collect();
    stops.extend([done - 1, done]);
    stops.sort_unstable();
    stops.dedup();
    assert!(stops.windows(2).all(|pair| pair[0] < pair[1]));
    let slow = replay(elf, false, &stops);
    let fast = replay(elf, true, &stops);
    assert_eq!(fast.events, slow.events, "UART byte completion ticks");
    assert_eq!(
        fast.milestones, slow.milestones,
        "CPU and SCS at tick boundaries"
    );
    assert_eq!(fast.done_tick, slow.done_tick, "DONE write tick");
    assert!(fast.slept && slow.slept, "idle hook must execute WFI");
    assert!(fast.batched > 0, "run_until must batch CPU ticks");
    assert_eq!(
        slow.tick_milestones
            .iter()
            .map(|&(_, tick)| tick)
            .collect::<Vec<_>>(),
        [3, 4, 6, 7, 8, 9, 12, 16]
    );
    for &(physical, rtos) in &slow.tick_milestones {
        assert!(
            (physical / 125_000).abs_diff(u64::from(rtos)) <= 1,
            "RTOS tick {rtos} at virtual tick {physical}"
        );
    }
    let transcript: Vec<u8> = fast.events.iter().map(|&(_, b)| b).collect();
    assert_eq!(
        transcript,
        include_bytes!("firmware-freertos/expected/freertos_demo.txt")
    );
    let done = fast.done_tick.expect("DONE marker");
    assert!((done / 125_000).abs_diff(17) <= 1, "DONE tick {done}");
    let names: Vec<String> = slow
        .tick_milestones
        .iter()
        .map(|&(_, rtos)| format!("rtos_{rtos}"))
        .collect();
    let mut values = vec![("done", done)];
    values.extend(
        names
            .iter()
            .zip(&slow.tick_milestones)
            .map(|(name, &(tick, _))| (name.as_str(), tick)),
    );
    check("rp2040 freertos_e2e", elf, KNOWN_BUILDS, &values);
    for (line, tick) in [
        (b"A 1 t=3".as_slice(), 3),
        (b"N 1 t=7", 7),
        (b"T 3 t=12", 12),
    ] {
        assert!(
            transcript.windows(line.len()).any(|w| w == line),
            "missing milestone {tick}"
        );
    }
}
