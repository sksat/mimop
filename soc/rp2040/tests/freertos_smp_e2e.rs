//! Upstream FreeRTOS RP2040 SMP port on deterministic virtual time.
use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_rp2040::system::Rp2040System;
use mimop_testkit::firmware::{M0Project, build_m0_project};
use mimop_testkit::firmware_pins::{KnownBuild, check};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

const BASE: u32 = 0x2004_1000;
const DONE_VALUE: u32 = 0x444f_4e45;
const END: u64 = 4_800_000;
const MILESTONES: [u64; 6] = [100_000, 500_000, 2_400_000, 2_800_000, 4_000_000, 4_600_000];
const KNOWN_BUILDS: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "16560e1633c02b11",
        toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
        values: &[
            ("timer_1", 3_313_075),
            ("timer_2", 3_813_075),
            ("timer_3", 4_313_071),
            ("timerawl_done", 33_958),
            ("rtos_done", 33),
            ("done", 4_244_804),
            ("wake", 2_730_954),
        ],
    },
    KnownBuild {
        fingerprint: "004af8b3698924b0",
        toolchain: "arm-none-eabi-gcc 13.2.1 (ubuntu-24.04 15:13.2.rel1-2, CI)",
        values: &[
            ("timer_1", 3_313_191),
            ("timer_2", 3_813_191),
            ("timer_3", 4_313_187),
            ("timerawl_done", 33_962),
            ("rtos_done", 33),
            ("done", 4_245_273),
            ("wake", 2_731_057),
        ],
    },
    KnownBuild {
        fingerprint: "e5fde080f644fbb7",
        toolchain: "arm-none-eabi-gcc 14.2.1 (ubuntu-26.04 15:14.2.rel1-1)",
        values: &[
            ("timer_1", 3_313_139),
            ("timer_2", 3_813_139),
            ("timer_3", 4_313_135),
            ("timerawl_done", 33_961),
            ("rtos_done", 33),
            ("done", 4_245_248),
            ("wake", 2_731_007),
        ],
    },
];
static FIRMWARE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
fn firmware() -> Option<&'static Vec<u8>> {
    FIRMWARE
        .get_or_init(|| {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let dir = root.join("tests/firmware-freertos-smp");
            let old = root.join("tests/firmware-freertos");
            let kernel = root.join("../../third_party/freertos-kernel");
            if !kernel.join("tasks.c").exists() {
                mimop_testkit::toolchain::require_toolchain_or_skip(
                    "FreeRTOS-Kernel submodule not initialised; run \
                     `git submodule update --init third_party/freertos-kernel`",
                );
                return None;
            }
            let port = kernel.join("portable/ThirdParty/GCC/RP2040");
            let sources = [
                dir.join("startup.s"),
                dir.join("main.c"),
                dir.join("sdk-shim/multicore.c"),
                old.join("uart.c"),
                old.join("libc_min.c"),
                kernel.join("tasks.c"),
                kernel.join("list.c"),
                kernel.join("queue.c"),
                kernel.join("timers.c"),
                kernel.join("event_groups.c"),
                kernel.join("portable/MemMang/heap_4.c"),
                port.join("port.c"),
            ];
            let refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
            build_m0_project(&M0Project {
                sources: &refs,
                includes: &[
                    &dir,
                    &dir.join("sdk-shim"),
                    &kernel.join("include"),
                    &port.join("include"),
                ],
                defines: &[],
                linker_script: &dir.join("minimal.ld"),
            })
        })
        .as_ref()
}

#[test]
fn freertos_smp_restore_continuations() {
    let Some(elf) = firmware() else { return };
    let start = Instant::now();
    let make = || {
        let mut system = Rp2040System::new();
        system.load_elf(elf).unwrap();
        system
    };
    let mut probe = make();
    let mut both_sleeping = None;
    while probe.current_tick.0 < 3_000_000 {
        probe.run_until(Tick((probe.current_tick.0 + 100).min(3_000_000)));
        if probe.core0.is_sleeping() && probe.core1.is_sleeping() {
            both_sleeping = Some(probe.current_tick.0);
            break;
        }
    }
    let both_sleeping = both_sleeping.expect("both FreeRTOS cores sleep");
    for split in [100_000, 500_000, 2_400_000, both_sleeping, 4_000_000] {
        let mut reference = make();
        reference.run_until(Tick(split));
        let mut uart = reference.periph.uart0.drain_tx();
        let bytes = reference.save_state().unwrap();
        let mut restored = Rp2040System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.save_state().unwrap(), bytes);
        let mut restored_uart = uart.clone();
        let step_end = split + 5_000;
        while restored.current_tick.0 < step_end && !restored.is_halted() {
            restored.step_one();
        }
        reference.run_until(Tick(step_end));
        uart.extend(reference.periph.uart0.drain_tx());
        restored_uart.extend(restored.periph.uart0.drain_tx());
        reference.run_until(Tick(4_600_000));
        restored.run_until(Tick(4_600_000));
        uart.extend(reference.periph.uart0.drain_tx());
        restored_uart.extend(restored.periph.uart0.drain_tx());
        assert_eq!(uart, restored_uart, "UART at {split}");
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
    eprintln!("FreeRTOS SMP restore: {:.2?}", start.elapsed());
}
#[derive(Debug, PartialEq, Eq)]
struct Observation {
    uart: Vec<(u64, u8)>,
    done_tick: Option<u64>,
    milestones: Vec<(u64, String, String, String, String, [u32; 19])>,
    words: [u32; 19],
    slept: [bool; 2],
    last_core1_sleep_before_wake: Option<u64>,
    fifo_irq: [bool; 2],
    tick_samples: Vec<(u64, u32)>,
    core0_systick_edges: Vec<u64>,
    batched_ticks: u64,
    fused_dual_ticks: u64,
}
fn words(sys: &Rp2040System) -> [u32; 19] {
    std::array::from_fn(|i| sys.bus.sram().read32(BASE + (i as u32) * 4).unwrap())
}
fn replay(elf: &[u8], batched: bool) -> Observation {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("load SMP firmware");
    let mut result = Observation {
        uart: Vec::new(),
        done_tick: None,
        milestones: Vec::new(),
        words: [0; 19],
        slept: [false; 2],
        last_core1_sleep_before_wake: None,
        fifo_irq: [false; 2],
        tick_samples: Vec::new(),
        core0_systick_edges: Vec::new(),
        batched_ticks: 0,
        fused_dual_ticks: 0,
    };
    while sys.current_tick.0 < END {
        let now = sys.current_tick.0;
        let next_systick = sys.core0.scs.systick.next_fire();
        if batched {
            let milestone = MILESTONES.iter().copied().find(|&t| t > now).unwrap_or(END);
            let uart_due = sys.periph.uart0.next_tx_due(now).unwrap_or(now + 10_000);
            let target = (now + 10_000)
                .min(uart_due.max(now + 1))
                .min(milestone)
                .min(END);
            sys.run_until(Tick(target));
        } else {
            sys.step_one();
        }
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
        let tick = sys.current_tick.0;
        if !batched
            && next_systick <= tick
            && result.core0_systick_edges.last() != Some(&next_systick)
        {
            result.core0_systick_edges.push(next_systick);
        }
        let w = words(&sys);
        assert_eq!(w[0], 0, "FAIL at virtual tick {tick}");
        result.slept[0] |= sys.core0.is_sleeping();
        result.slept[1] |= sys.core1.is_sleeping();
        if !batched
            && result.core0_systick_edges.len() == 19
            && w[6] == 0
            && sys.core1.is_sleeping()
        {
            result.last_core1_sleep_before_wake = Some(tick);
        }
        result.fifo_irq[0] |= sys.core0.cpu.ipsr == 31;
        result.fifo_irq[1] |= sys.core1.cpu.ipsr == 32;
        if !batched && w[12] as usize > result.tick_samples.len() {
            assert_eq!(w[12] as usize, result.tick_samples.len() + 1);
            result
                .tick_samples
                .push((tick, w[13 + result.tick_samples.len()]));
        }
        result
            .uart
            .extend(sys.periph.uart0.drain_tx().into_iter().map(|b| (tick, b)));
        if !batched && result.done_tick.is_none() && w[1] == DONE_VALUE {
            result.done_tick = Some(tick);
        }
        if MILESTONES.contains(&tick) {
            result.milestones.push((
                tick,
                format!("{:?}", sys.core0.cpu),
                format!("{:?}", sys.core0.scs),
                format!("{:?}", sys.core1.cpu),
                format!("{:?}", sys.core1.scs),
                w,
            ));
        }
    }
    result.words = words(&sys);
    result.batched_ticks = sys.batched_ticks();
    result.fused_dual_ticks = sys.fused_dual_ticks();
    result
}
#[test]
fn freertos_smp_demo() {
    let Some(elf) = firmware() else { return };
    let start = Instant::now();
    let fast = replay(elf, true);
    let slow = replay(elf, false);
    let second = replay(elf, true);
    eprintln!("FreeRTOS SMP E2E wall time: {:.2?}", start.elapsed());
    assert_eq!(fast.uart, slow.uart, "UART completion ticks");
    assert_eq!(fast.words, slow.words, "SMP SRAM words");
    assert_eq!(fast.milestones, slow.milestones, "both CPU and SCS states");
    assert_eq!(fast.milestones.len(), MILESTONES.len());
    assert_eq!(fast, second, "independent run_until replays");
    assert!(fast.batched_ticks > 0);
    assert!(fast.fused_dual_ticks > 0);
    assert!(slow.slept.into_iter().all(|v| v), "both cores executed WFI");
    let wake_edge = slow.core0_systick_edges[19];
    assert!(
        slow.last_core1_sleep_before_wake
            .is_some_and(|tick| (wake_edge - 125_000..wake_edge).contains(&tick)),
        "core 1 slept in the RTOS tick before tick-hook wake: last={:?}, edge={wake_edge}",
        slow.last_core1_sleep_before_wake
    );
    for pair in slow.core0_systick_edges.windows(2) {
        assert_eq!(pair[1] - pair[0], 125_000, "core-0 SysTick period");
    }
    assert!(
        slow.fifo_irq.into_iter().all(|v| v),
        "both FIFO IRQ handlers entered"
    );
    let transcript: Vec<_> = fast.uart.iter().map(|&(_, b)| b).collect();
    assert_eq!(
        transcript,
        include_bytes!("firmware-freertos-smp/expected/freertos_smp_demo.txt")
    );
    let mut lines = Vec::new();
    let mut line = Vec::new();
    for &(tick, byte) in &fast.uart {
        if byte == b'\n' {
            lines.push((tick, String::from_utf8(std::mem::take(&mut line)).unwrap()));
        } else {
            line.push(byte);
        }
    }
    let timer_ticks: Vec<u64> = lines
        .iter()
        .filter(|(_, text)| text.starts_with("TIMER "))
        .map(|(tick, _)| *tick)
        .collect();
    assert_eq!(timer_ticks.len(), 3);
    let timer_edges: Vec<_> = timer_ticks
        .iter()
        .map(|&tick| {
            let (index, _) = slow
                .core0_systick_edges
                .iter()
                .enumerate()
                .rev()
                .find(|&(_, &edge)| edge <= tick)
                .expect("TIMER line followed a SysTick edge");
            index
        })
        .collect();
    assert!(timer_edges.windows(2).all(|pair| pair[1] - pair[0] == 4));
    let migrate_tick = lines
        .iter()
        .find(|(_, text)| text.starts_with("MIGRATE "))
        .expect("MIGRATE line")
        .0;
    assert!((migrate_tick..migrate_tick + 250_000).contains(&timer_ticks[0]));
    for pair in timer_ticks.windows(2) {
        assert!(
            pair[1].abs_diff(pair[0]).abs_diff(500_000) <= 1_000,
            "4 ms software timer UART completion ticks: {timer_ticks:?}"
        );
    }
    let wake_tick = lines
        .iter()
        .find(|(_, text)| text.starts_with("WAKE "))
        .unwrap()
        .0;
    assert!(
        (20 * 125_000..20 * 125_000 + 300_000).contains(&wake_tick),
        "WAKE UART completion tick: {wake_tick}"
    );
    assert!(lines.iter().all(|(tick, _)| *tick < END));
    let done_tick = slow.done_tick.expect("DONE was not reached");
    assert_eq!(fast.words[0], 0);
    assert_eq!(fast.words[1], DONE_VALUE);
    assert_eq!(&fast.words[4..6], &[3, 3], "both pinned tasks ran");
    assert_eq!(&fast.words[7..9], &[16, 16]);
    assert_eq!(fast.words[6], 20, "tick-hook wake reached core 1");
    assert_eq!(fast.words[9], 0xa, "floating tasks' core mask");
    let edges_at_done = slow
        .core0_systick_edges
        .iter()
        .filter(|&&edge| edge <= done_tick)
        .count() as u64;
    // A SysTick edge may occur between xTaskGetTickCount and the DONE marker store.
    assert!(
        (u64::from(fast.words[18])..=u64::from(fast.words[18]) + 1).contains(&edges_at_done),
        "RTOS tick at DONE must agree with physical core-0 SysTick fires"
    );
    assert!(
        (u64::from(fast.words[17]) * 125..=u64::from(fast.words[17]) * 125 + 125)
            .contains(&done_tick),
        "DONE store should follow its TIMERAWL read by only a few instructions"
    );
    assert!(
        fast.words[2] > 0 && fast.words[3] > 0,
        "idle hooks ran on both cores"
    );
    assert!(fast.words[10] + fast.words[11] > 0, "passive idle hook ran");
    let samples: Vec<_> = slow.tick_samples.iter().map(|&(_, t)| t).collect();
    // FreeRTOS skips the hook for a tick that arrives while the scheduler is suspended.
    // Tick 3 falls into the start-up output, where the compiler decides whether it does.
    let hooked = samples.strip_prefix(&[3]).unwrap_or(&samples);
    assert_eq!(hooked, [10, 20, 30]);
    assert_eq!(fast.words[12] as usize, samples.len());
    assert!(
        slow.tick_samples
            .windows(2)
            .all(|pair| pair[0].0 < pair[1].0)
    );
    for &(physical, rtos) in &slow.tick_samples {
        assert!(
            (physical / 125_000).abs_diff(u64::from(rtos)) <= 1,
            "RTOS tick {rtos} at {physical}"
        );
    }
    check(
        "rp2040 freertos_smp_e2e",
        elf,
        KNOWN_BUILDS,
        &[
            ("timer_1", timer_ticks[0]),
            ("timer_2", timer_ticks[1]),
            ("timer_3", timer_ticks[2]),
            ("timerawl_done", u64::from(fast.words[17])),
            ("rtos_done", u64::from(fast.words[18])),
            ("done", done_tick),
            ("wake", wake_tick),
        ],
    );
}
