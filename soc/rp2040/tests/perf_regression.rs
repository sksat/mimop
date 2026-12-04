//! Performance regression tests.
//!
//! Thresholds use two layers:
//! 1. **Ratio-based**: relative to a baseline run (`B .` infinite loop) so
//!    thresholds scale with machine speed automatically.
//! 2. **Absolute floor**: a minimum steps/sec that must be met regardless of
//!    baseline, as a sanity check against catastrophic regressions.
//!
//! NOTE: tests within this binary are serialized via a Mutex — concurrent
//! measurements steal CPU from each other and flake the floors (observed
//! repeatedly before 2026-06). Other test *binaries* may still run in
//! parallel under `cargo test --workspace`, so ratio thresholds stay
//! conservative and `PERF_REPS` takes the best of N runs.
//!
//! Scenario gates drive the per-tick reference path (`step_one`), like the
//! baseline; `batch_gain_blink_simple` (single core), `batch_gain_pio_blink`
//! (active PIO), and
//! `batch_gain_dualcore_idle` (dual core) gate the `run_until` batch path
//! separately against `step_one`.
//!
//! Run with: `cargo test --release -p essiun-rp2040 --test perf_regression`
//!       or: `cargo test -p essiun-rp2040 --test perf_regression` (debug, relaxed floors)

use essiun_core::time::{Tick, TickDelta};
use essiun_rp2040::system::Rp2040System;
use essiun_testkit::firmware;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Instant;

/// Wall-clock perf gate: enforced in release builds only. Debug builds
/// (what CI's `cargo test --workspace` runs) are unoptimised and run on
/// shared runners, so their timing ratios flake without saying anything
/// about the shipped build; there a miss is only reported on stderr
/// (visible in CI logs even for passing tests). Structural checks
/// (fused/batched tick counts, halts) stay plain `assert!`s.
macro_rules! perf_gate {
    ($cond:expr, $($arg:tt)+) => {
        let ok: bool = $cond;
        if !ok {
            if cfg!(debug_assertions) {
                // Write to the process stderr directly: libtest captures
                // `eprintln!` of passing tests, which would hide this in CI.
                use std::io::Write as _;
                let _ = writeln!(
                    std::io::stderr(),
                    "perf gate (not enforced in debug): {}",
                    format!($($arg)+)
                );
            } else {
                panic!($($arg)+);
            }
        }
    };
}

/// Serialize all perf tests in this binary: overlapping measurements
/// squeeze each other (one observed run: blink 4.84e7 → 2.84e7 sps purely
/// from sibling perf tests running concurrently). Poison is ignored — a
/// failed sibling must not abort the remaining measurements.
static PERF_SERIAL: Mutex<()> = Mutex::new(());

fn serialize_perf_test() -> MutexGuard<'static, ()> {
    PERF_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

static BLINK_SIMPLE_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "blink_simple"));
static TIMER_IRQ_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "timer_irq"));
static PIO_BLINK_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_c(MANIFEST_DIR, "pio_blink"));
static PIO_WS2812_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_c(MANIFEST_DIR, "pio_ws2812"));
static PIO_UART_TX_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_c(MANIFEST_DIR, "pio_uart_tx"));
static DMA_MEMCPY_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_c(MANIFEST_DIR, "dma_memcpy"));
static DUALCORE_IDLE_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "dualcore_idle"));
static DUALCORE_CONTENTION_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "dualcore_contention"));
static ARITH_LOOP_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_c(MANIFEST_DIR, "arith_loop"));
static DECODE_THRASH_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "decode_thrash"));

fn create_system(elf: &[u8]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("failed to load ELF");
    sys
}

/// Create a system with a tight infinite loop (`B .` = 0xE7FE) in SRAM.
/// This is the simplest possible workload: CPU decode + execute, no memory
/// access patterns, no peripheral interaction, no GPIO.
fn create_nop_loop_system() -> Rp2040System {
    let mut sys = Rp2040System::new();
    let pc = 0x2000_0000u32;
    sys.bus.sram_mut().load(pc, &0xE7FEu16.to_le_bytes()); // B .
    sys.core0.cpu.pc = pc;
    sys.core0.cpu.sp_main = 0x2004_2000;
    sys
}

/// Measure steps/sec for a given firmware and step count.
/// Includes a warmup run to stabilize caches before measurement.
/// Number of measurement repetitions for best-of-N timing.
///
/// Each test takes the **maximum** sps across `PERF_REPS` runs to filter
/// out one-off slowdowns from system load (CI runners run multiple test
/// binaries in parallel and the OS scheduler can preempt a single
/// measurement). The implementation isn't actually slower across runs —
/// any individual slow run is system noise, so `max` is the right
/// reduction (vs. mean or median).
///
/// 3 reps balances flake suppression against runtime: each rep is ~1-2s,
/// so a perf test crosses ~5-10s total (warmup + 3 reps + 3 baseline reps).
const PERF_REPS: usize = 3;

/// How a workload is driven: the per-tick reference path (`step_one`) or
/// `run_until`, which batches CPU-only ticks (DESIGN.md §12 "バッチ実行").
#[derive(Clone, Copy)]
enum Drive {
    PerTick,
    RunUntil,
}

fn drive(sys: &mut Rp2040System, ticks: u64, how: Drive) {
    match how {
        Drive::PerTick => {
            for _ in 0..ticks {
                sys.step_one();
            }
        }
        Drive::RunUntil => sys.run_until(Tick::ZERO + TickDelta(ticks)),
    }
}

/// Per-tick (`step_one`) steps/sec. The scenario gates below measure this
/// path so batching cannot hide a per-tick regression; the batch path has
/// its own gate (`batch_gain_blink_simple`).
fn measure_steps_per_sec(elf: &Option<Vec<u8>>, steps: u64) -> Option<f64> {
    measure_steps_per_sec_with(elf, steps, Drive::PerTick)
}

fn measure_steps_per_sec_with(elf: &Option<Vec<u8>>, steps: u64, how: Drive) -> Option<f64> {
    let elf = elf.as_ref()?;
    // Warmup: run the same firmware to warm instruction/data caches.
    // One warmup is sufficient — subsequent measurements re-use the same
    // caches.
    let warmup_steps = steps.max(100_000) / 5;
    let mut warmup = create_system(elf);
    drive(&mut warmup, warmup_steps, how);

    // Best of PERF_REPS measurements.
    let mut best = 0.0_f64;
    for _ in 0..PERF_REPS {
        let mut sys = create_system(elf);
        let start = Instant::now();
        drive(&mut sys, steps, how);
        let elapsed = start.elapsed();
        best = best.max(steps as f64 / elapsed.as_secs_f64());
    }
    Some(best)
}

// ---------------------------------------------------------------------------
// Baseline calibration
// ---------------------------------------------------------------------------

const BASELINE_STEPS: u64 = 1_000_000;

/// Measure baseline steps/sec fresh.
///
/// Called inline by each test to minimize timing drift between baseline
/// and workload measurement. Uses NOP loop (B .) — the simplest possible
/// workload with no memory access patterns or peripheral interaction.
///
/// The baseline drives the per-tick reference path (`step_one`), not
/// `run_until`: `run_until` batches CPU-only ticks (DESIGN.md §12), which
/// would make `B .` ~2x faster than any per-tick workload and turn the
/// ratio into a measure of batchability instead of machine speed.
fn measure_baseline_sps() -> f64 {
    // Warmup
    let mut warmup = create_nop_loop_system();
    drive(&mut warmup, 200_000, Drive::PerTick);

    // Best of PERF_REPS measurements (matches `measure_steps_per_sec`).
    let mut best = 0.0_f64;
    for _ in 0..PERF_REPS {
        let mut sys = create_nop_loop_system();
        let start = Instant::now();
        drive(&mut sys, BASELINE_STEPS, Drive::PerTick);
        let elapsed = start.elapsed();
        best = best.max(BASELINE_STEPS as f64 / elapsed.as_secs_f64());
    }
    best
}

/// Absolute floor with debug/release awareness.
/// Debug builds get 20x more headroom since they're much slower.
fn floor_sps(release_sps: f64) -> f64 {
    if cfg!(debug_assertions) {
        release_sps / 20.0
    } else {
        release_sps
    }
}

/// Assert that `actual_sps` meets both:
/// - at least `min_ratio` of the baseline (machine-relative)
/// - at least `abs_floor` steps/sec (absolute minimum)
fn assert_perf(name: &str, actual_sps: f64, min_ratio: f64, abs_floor: f64, hint: &str) {
    let baseline = measure_baseline_sps();
    let actual_ratio = actual_sps / baseline;
    let floor = floor_sps(abs_floor);

    eprintln!(
        "  {name}: {actual_sps:.2e} steps/sec, {:.1}% of baseline ({baseline:.2e}), \
         threshold >= {:.1}%, floor {floor:.2e}",
        actual_ratio * 100.0,
        min_ratio * 100.0,
    );

    perf_gate!(
        actual_ratio >= min_ratio,
        "{name}: {actual_sps:.1e} steps/sec = {:.1}% of baseline ({baseline:.1e}), \
         expected >= {:.1}%. {hint}",
        actual_ratio * 100.0,
        min_ratio * 100.0,
    );
    perf_gate!(
        actual_sps >= floor,
        "{name}: {actual_sps:.1e} steps/sec below absolute floor {floor:.1e}. {hint}",
    );
}

// ---------------------------------------------------------------------------
// Overall throughput
// ---------------------------------------------------------------------------

/// blink_simple 500k steps.
#[test]
fn throughput_blink_simple_500k() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&BLINK_SIMPLE_ELF, 500_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "blink_simple_500k",
        sps,
        0.45, // Relaxed from 0.50: CI shared runners have ~5% noise margin
        30_000_000.0,
        "Check: overall emulation throughput.",
    );
}

/// blink_simple 2M steps: sustained throughput.
#[test]
fn throughput_blink_simple_2m() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&BLINK_SIMPLE_ELF, 2_000_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "blink_simple_2m",
        sps,
        0.45, // Relaxed from 0.50: CI shared runners have ~5% noise margin
        30_000_000.0,
        "Check: sustained throughput, possible cache effects.",
    );
}

/// Batch path: `run_until` on blink_simple (`b .` after GPIO setup, so
/// almost every tick is batchable) against `step_one` on the same
/// firmware. Host instruction counts give ~2.2x (DESIGN.md §12); the gate
/// leaves room for timing noise but trips if batching stops paying off
/// (windows refused, or the batch loop growing per-tick work).
#[test]
fn batch_gain_blink_simple() {
    let _serial = serialize_perf_test();
    let steps = 2_000_000;
    let Some(per_tick) = measure_steps_per_sec_with(&BLINK_SIMPLE_ELF, steps, Drive::PerTick)
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let batched = measure_steps_per_sec_with(&BLINK_SIMPLE_ELF, steps, Drive::RunUntil).unwrap();
    let gain = batched / per_tick;
    let min_gain = 1.5;
    eprintln!(
        "  batch_gain_blink_simple: run_until {batched:.2e} / step_one {per_tick:.2e} \
         = {gain:.2}x, threshold >= {min_gain:.2}x"
    );
    perf_gate!(
        gain >= min_gain,
        "run_until is only {gain:.2}x step_one on blink_simple, expected >= {min_gain}x. \
         Check: cpu_only_window refusals, run_cpu_only per-tick work."
    );
}

/// Active PIO batch path on pio_blink. Host instructions per tick are
/// 386 for `step_one` and 196 for `run_until` (1.97x). The previous main
/// measured 496 / 375.7 (1.32x). Release wall clock measured 1.75-1.84x
/// here and ~1.62x on a reviewer's host; debug measured 1.53-1.54x.
#[test]
fn batch_gain_pio_blink() {
    let _serial = serialize_perf_test();
    let steps = 1_000_000;
    let Some(per_tick) = measure_steps_per_sec_with(&PIO_BLINK_ELF, steps, Drive::PerTick) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let batched = measure_steps_per_sec_with(&PIO_BLINK_ELF, steps, Drive::RunUntil).unwrap();
    let gain = batched / per_tick;
    let min_gain = if cfg!(debug_assertions) { 1.30 } else { 1.45 };
    eprintln!(
        "  batch_gain_pio_blink: run_until {batched:.2e} / step_one {per_tick:.2e} = {gain:.2}x, threshold >= {min_gain:.2}x"
    );
    perf_gate!(
        gain >= min_gain,
        "PIO blink batch gain {gain:.2}x below {min_gain:.2}x"
    );
}

fn check_pio_firmware_gain(name: &str, elf: &LazyLock<Option<Vec<u8>>>) {
    let _serial = serialize_perf_test();
    let steps = 1_000_000;
    let Some(per_tick) = measure_steps_per_sec_with(elf, steps, Drive::PerTick) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(&format!(
            "{name}: arm-none-eabi toolchain not available"
        ));
        return;
    };
    let batched = measure_steps_per_sec_with(elf, steps, Drive::RunUntil).unwrap();
    let gain = batched / per_tick;
    let min_gain = if cfg!(debug_assertions) { 1.5 } else { 2.0 };
    eprintln!(
        "  batch_gain_{name}: run_until {batched:.2e} / step_one {per_tick:.2e} = {gain:.2}x, threshold >= {min_gain:.2}x"
    );
    perf_gate!(
        gain >= min_gain,
        "{name} batch gain {gain:.2}x below {min_gain:.2}x"
    );
}

#[test]
fn batch_gain_pio_ws2812() {
    check_pio_firmware_gain("pio_ws2812", &PIO_WS2812_ELF);
}

#[test]
fn batch_gain_pio_uart_tx() {
    check_pio_firmware_gain("pio_uart_tx", &PIO_UART_TX_ELF);
}

/// Dual-core batch path: `run_until` on dualcore_idle (both cores on
/// `b .`, batched in lockstep: CPU0 then CPU1 every tick, tail skipped)
/// against `step_one`. The gain floor is a loose wall-clock bound;
/// the fused-loop share is the deterministic check.
#[test]
fn batch_gain_dualcore_idle() {
    let _serial = serialize_perf_test();
    let steps = 1_000_000;
    let Some(per_tick) = measure_steps_per_sec_with(&DUALCORE_IDLE_ELF, steps, Drive::PerTick)
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    // Deterministic part: dual-core lockstep windows must actually open.
    // This is what the gate exists to catch, and unlike the wall-clock
    // ratio below it cannot flake on a loaded runner.
    let mut sys = create_system(DUALCORE_IDLE_ELF.as_ref().unwrap());
    // `drive` runs to an absolute tick: warm up to 200k, measure to 1.2M.
    drive(&mut sys, 200_000, Drive::RunUntil);
    let before = sys.fused_dual_ticks();
    drive(&mut sys, 200_000 + steps, Drive::RunUntil);
    let fused_share = (sys.fused_dual_ticks() - before) as f64 / steps as f64;
    assert!(
        fused_share >= 0.9,
        "only {:.1}% of dualcore_idle ticks ran in the fused dual loop",
        fused_share * 100.0
    );

    let batched = measure_steps_per_sec_with(&DUALCORE_IDLE_ELF, steps, Drive::RunUntil).unwrap();
    let gain = batched / per_tick;
    // Assert the loose wall-clock floor in release only; debug reports it.
    // The fused share above is deterministic even on a loaded runner.
    let min_gain = 1.25;
    eprintln!(
        "  batch_gain_dualcore_idle: run_until {batched:.2e} / step_one {per_tick:.2e} \
         = {gain:.2}x, threshold >= {min_gain:.2}x"
    );
    perf_gate!(
        gain >= min_gain,
        "run_until is only {gain:.2}x step_one on dualcore_idle, expected >= {min_gain}x. \
         Check: cpu_only_window refusals with core 1 running, run_cpu_only per-tick work."
    );
}

/// Fused core-0 loop on arith_loop (SRAM memcpy, stack traffic, calls).
/// Host instruction counts put `run_until` at about 4.2x `step_one`
/// (DESIGN.md §12.1). Before code-line invalidation every SRAM store
/// flushed both decode caches and the ratio was about 1.14x, so the gate
/// trips if per-store invalidation comes back or the fused loop stops
/// being taken.
#[test]
fn batch_gain_arith_loop() {
    let _serial = serialize_perf_test();
    let steps = 1_000_000;
    let Some(per_tick) = measure_steps_per_sec_with(&ARITH_LOOP_ELF, steps, Drive::PerTick) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let batched = measure_steps_per_sec_with(&ARITH_LOOP_ELF, steps, Drive::RunUntil).unwrap();
    let gain = batched / per_tick;
    // The default test profile measures about 1.9x; release about 4x or more.
    let min_gain = if cfg!(debug_assertions) { 1.4 } else { 2.0 };
    eprintln!(
        "  batch_gain_arith_loop: run_until {batched:.2e} / step_one {per_tick:.2e} \
         = {gain:.2}x, threshold >= {min_gain:.2}x"
    );
    perf_gate!(
        gain >= min_gain,
        "run_until is only {gain:.2}x step_one on arith_loop, expected >= {min_gain}x. \
         Check: run_core0_quiet slow-path breaks, decode cache flushes on SRAM stores."
    );
}

// ---------------------------------------------------------------------------
// Per-optimization scenario tests
// ---------------------------------------------------------------------------

/// Idle peripherals: PIO inactive, DMA inactive, Timer no alarms, no IRQs.
/// Exercises gpio_dirty skip, all idle peripheral guards, IRQ settle skips.
#[test]
fn perf_idle_peripherals() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&BLINK_SIMPLE_ELF, 1_000_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "idle_peripherals",
        sps,
        0.45, // Relaxed from 0.50: CI shared runners have ~5% noise margin
        30_000_000.0,
        "Check: gpio_dirty, PIO/DMA/Timer idle skips, IRQ settle guards.",
    );
}

/// Active Timer with IRQs.
/// Exercises Timer next_due, settle_timer_irqs, NVIC pending check.
#[test]
fn perf_timer_irq_active() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&TIMER_IRQ_ELF, 500_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "timer_irq",
        sps,
        0.32, // Relaxed from 0.40: observed 38.8% under heavy parallel CI
        // load. A real timer-IRQ regression would drop ratio well below
        // 0.32 (e.g. 50% slowdown → ~25%).
        25_000_000.0,
        "Check: Timer next_due, settle_timer_irqs, NVIC check_pending.",
    );
}

/// Active PIO: SM enabled, executing instructions every cycle.
/// Exercises PIO active_sm_count > 0 path, PIO step, gpio_dirty set.
#[test]
fn perf_pio_active() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&PIO_BLINK_ELF, 500_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "pio_blink",
        sps,
        0.08,
        7_000_000.0,
        "Check: PIO active_sm_count, step, gpio_dirty resolve.",
    );
}

/// Active DMA: channel transferring data.
/// Exercises DMA active_count > 0 path, step_dma, bus read/write.
#[test]
fn perf_dma_active() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&DMA_MEMCPY_ELF, 500_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "dma_memcpy",
        sps,
        0.40,
        25_000_000.0,
        "Check: DMA active_count, step_dma, bus access.",
    );
}

// ---------------------------------------------------------------------------
// Dual-core scenarios
// ---------------------------------------------------------------------------

/// Dual-core idle: both cores run `B .` with no SRAM writes.
/// Exercises dual-core dispatch overhead when has_prior_sram_owner() = false
/// (CPU1 snapshot is skipped).
#[test]
fn perf_dualcore_idle() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&DUALCORE_IDLE_ELF, 500_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "dualcore_idle",
        sps,
        0.30,
        15_000_000.0,
        "Check: dual-core overhead, has_prior_sram_owner=false skip.",
    );
}

/// Dual-core SRAM contention: both cores write to the same SRAM bank every tick.
/// Exercises has_prior_sram_owner() = true, CPU1 snapshot creation, and
/// rollback on contention.
#[test]
fn perf_dualcore_contention() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&DUALCORE_CONTENTION_ELF, 500_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "dualcore_contention",
        sps,
        0.002, // Relaxed from 0.003. The contention path (snapshot+rollback
        // every tick) is far more load-sensitive than the NOP-loop baseline:
        // measured ~0.45% of baseline unloaded, but ~0.30% on shared CI runners
        // (two observed failures at 0.298% / 0.300%, right on the old 0.3%
        // boundary). 0.2% clears the worst observed value with ~33% headroom
        // while still catching a real regression (~50% contention slowdown
        // drops the unloaded ratio below 0.2%); the absolute floor backstops
        // catastrophic slowdowns.
        300_000.0,
        "Check: has_prior_sram_owner=true, CPU1 snapshot+rollback.",
    );
}

// ---------------------------------------------------------------------------
// Decode cache scenarios
// ---------------------------------------------------------------------------

/// Decode cache thrash: 5000 unique instruction addresses in a loop (10KB),
/// exceeding the 4096-entry (8KB) decode cache. Near-100% miss rate.
/// Compared with blink_simple (100% hit), the ratio detects cache regressions.
#[test]
fn perf_decode_cache_thrash() {
    let _serial = serialize_perf_test();
    let Some(sps) = measure_steps_per_sec(&DECODE_THRASH_ELF, 500_000) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    assert_perf(
        "decode_cache_thrash",
        sps,
        0.25, // Relaxed from 0.35: cache-miss-heavy workload is highly
        // sensitive to parallel CI runner load (observed 30% under load
        // vs 37% alone). A real cache regression would still drop ratio
        // well below 0.25 (e.g. 50% slowdown → ~18%).
        15_000_000.0,
        "Check: decode cache miss penalty, fetch+decode overhead.",
    );
}
