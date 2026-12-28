//! Performance regression tests.
//! Set `ESSIUN_PERF_RATIO_ONLY=1` to report host-dependent steps/sec floors
//! without enforcing them. Release ratio and gain gates still apply.
//!
//! Thresholds use two layers:
//! 1. **Ratio-based**: relative to a baseline run (`B .` infinite loop) so
//!    thresholds scale with machine speed automatically.
//! 2. **Absolute floor**: a minimum steps/sec that must be met regardless of
//!    baseline, as a sanity check against catastrophic regressions.
//!
//! Tests serialize within this binary. Each pair alternates reference and
//! candidate measurements and uses each side's best throughput independently.
//! Scenario gates compare firmware with a SRAM `B .` loop using `step_one`
//! for both. Batch gains compare `run_until` with `step_one` on the same firmware.
//!
//! Run with: `cargo test --release -p essiun-rp2040 --test perf_regression`
//!       or: `cargo test -p essiun-rp2040 --test perf_regression` (debug, relaxed floors)

use essiun_core::time::{Tick, TickDelta};
use essiun_rp2040::system::Rp2040System;
use essiun_testkit::firmware;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// CI enforces release ratios and gains. Debug timings are diagnostic only.
/// Structural checks remain mandatory in both builds.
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

const PERF_REPS: usize = 5;
const MIN_SAMPLE: Duration = Duration::from_millis(30);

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

/// Accumulate complete runs from reset to give faster paths comparable
/// timing windows. Only emulation time counts toward the sample.
fn measure_sample(make: &impl Fn() -> (Rp2040System, Drive), steps: u64) -> f64 {
    let mut elapsed = Duration::ZERO;
    let mut total = 0;
    while elapsed < MIN_SAMPLE {
        let (mut sys, how) = make();
        let start = Instant::now();
        drive(&mut sys, steps, how);
        elapsed += start.elapsed();
        total += steps;
    }
    total as f64 / elapsed.as_secs_f64()
}

fn measure_pair(
    reference: impl Fn() -> (Rp2040System, Drive),
    candidate: impl Fn() -> (Rp2040System, Drive),
    steps: u64,
) -> (f64, f64) {
    let steps = if cfg!(debug_assertions) {
        steps / 5
    } else {
        steps
    };
    let warmup = |(mut sys, how)| drive(&mut sys, steps / 5, how);
    warmup(reference());
    warmup(candidate());

    let mut best_reference = 0.0_f64;
    let mut best_candidate = 0.0_f64;
    for _ in 0..PERF_REPS {
        best_reference = best_reference.max(measure_sample(&reference, steps));
        best_candidate = best_candidate.max(measure_sample(&candidate, steps));
    }
    (best_reference, best_candidate)
}

fn measure_batch_pair(elf: &Option<Vec<u8>>, steps: u64) -> Option<(f64, f64)> {
    let elf = elf.as_ref()?;
    Some(measure_pair(
        || (create_system(elf), Drive::PerTick),
        || (create_system(elf), Drive::RunUntil),
        steps,
    ))
}

fn ratio_only() -> bool {
    std::env::var("ESSIUN_PERF_RATIO_ONLY").as_deref() == Ok("1")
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

/// Compare per-tick throughput with the SRAM loop and the absolute floor.
fn assert_perf(
    name: &str,
    elf: &Option<Vec<u8>>,
    steps: u64,
    min_ratio: f64,
    abs_floor: f64,
    hint: &str,
) {
    let Some(elf) = elf else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let (baseline, actual_sps) = measure_pair(
        || (create_nop_loop_system(), Drive::PerTick),
        || (create_system(elf), Drive::PerTick),
        steps,
    );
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
        ratio_only() || actual_sps >= floor,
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
    assert_perf(
        "blink_simple_500k",
        &BLINK_SIMPLE_ELF,
        500_000,
        0.45, // Allow five percentage points for shared-runner noise.
        30_000_000.0,
        "Check: overall emulation throughput.",
    );
}

/// blink_simple 2M steps: sustained throughput.
#[test]
fn throughput_blink_simple_2m() {
    let _serial = serialize_perf_test();
    assert_perf(
        "blink_simple_2m",
        &BLINK_SIMPLE_ELF,
        2_000_000,
        0.45, // Allow five percentage points for shared-runner noise.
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
    let Some((per_tick, batched)) = measure_batch_pair(&BLINK_SIMPLE_ELF, steps) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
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
    let Some((per_tick, batched)) = measure_batch_pair(&PIO_BLINK_ELF, steps) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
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
    let Some((per_tick, batched)) = measure_batch_pair(elf, steps) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(&format!(
            "{name}: arm-none-eabi toolchain not available"
        ));
        return;
    };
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
    let Some((per_tick, batched)) = measure_batch_pair(&DUALCORE_IDLE_ELF, steps) else {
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
    let Some((per_tick, batched)) = measure_batch_pair(&ARITH_LOOP_ELF, steps) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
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
    assert_perf(
        "idle_peripherals",
        &BLINK_SIMPLE_ELF,
        1_000_000,
        0.45, // Allow five percentage points for shared-runner noise.
        30_000_000.0,
        "Check: gpio_dirty, PIO/DMA/Timer idle skips, IRQ settle guards.",
    );
}

/// Active Timer with IRQs.
/// Exercises Timer next_due, settle_timer_irqs, NVIC pending check.
#[test]
fn perf_timer_irq_active() {
    let _serial = serialize_perf_test();
    assert_perf(
        "timer_irq",
        &TIMER_IRQ_ELF,
        500_000,
        0.32, // Allow for timer IRQ throughput variation under load.
        25_000_000.0,
        "Check: Timer next_due, settle_timer_irqs, NVIC check_pending.",
    );
}

/// Bound the cost of stepping PIO0 and resolving GPIO25 every tick.
#[test]
fn perf_pio_active() {
    let _serial = serialize_perf_test();
    assert_perf(
        "pio_blink",
        &PIO_BLINK_ELF,
        500_000,
        0.40,
        15_000_000.0,
        "Check step_due_pio_at and settle_gpio_with.",
    );
}

/// Active DMA: channel transferring data.
/// Exercises DMA active_count > 0 path, step_dma, bus read/write.
#[test]
fn perf_dma_active() {
    let _serial = serialize_perf_test();
    assert_perf(
        "dma_memcpy",
        &DMA_MEMCPY_ELF,
        500_000,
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
    assert_perf(
        "dualcore_idle",
        &DUALCORE_IDLE_ELF,
        500_000,
        0.30,
        15_000_000.0,
        "Check: dual-core overhead, has_prior_sram_owner=false skip.",
    );
}

/// Both cores store to the same SRAM bank once per three-instruction loop.
/// CPU1 snapshots its state when CPU0 owns a bank and rolls back only on a stall.
#[test]
fn perf_dualcore_contention() {
    let _serial = serialize_perf_test();
    assert_perf(
        "dualcore_contention",
        &DUALCORE_CONTENTION_ELF,
        500_000,
        0.30,
        10_000_000.0,
        "Check step_cpu for CPU1 snapshot cost and repeated SRAM stalls.",
    );
}

// ---------------------------------------------------------------------------
// Decode cache scenarios
// ---------------------------------------------------------------------------

/// Two blocks of 1000 NOPs and a BX alternate 32 KiB apart so every
/// fetch evicts its counterpart, isolating the decode miss penalty.
#[test]
fn perf_decode_cache_thrash() {
    let _serial = serialize_perf_test();
    assert_perf(
        "decode_cache_thrash",
        &DECODE_THRASH_ELF,
        500_000,
        0.25, // Allow for higher cache miss costs under load.
        15_000_000.0,
        "Check: decode cache miss penalty, fetch+decode overhead.",
    );
}

#[test]
fn perf_large_loop() {
    let _serial = serialize_perf_test();
    const TICKS: u64 = if cfg!(debug_assertions) {
        50_000
    } else {
        2_000_000
    };

    fn make(halfwords: usize) -> Rp2040System {
        let mut sys = create_nop_loop_system();
        let pc = sys.core0.cpu.pc;
        sys.core0.cpu.r[2] = pc + 0x10000;
        sys.core0.cpu.r[3] = pc | 1;
        // Each group depends on the previous SRAM result, with r0 as a cumulative checksum.
        let mut code = [0x6811u16, 0x3101, 0x6011, 0x1840].repeat(halfwords / 4);
        *code.last_mut().unwrap() = 0x4718;
        let bytes: Vec<_> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
        sys.bus.sram_mut().load(pc, &bytes);
        sys
    }

    let mut loops = [2048, 12288].map(|size| {
        let mut sys = make(size);
        sys.run_until(Tick(size as u64));
        assert_eq!(sys.current_tick, Tick(size as u64));
        assert_eq!(sys.core0.cpu.pc, 0x2000_0000);
        (sys, make(size), 0.0_f64)
    });
    for _ in 0..PERF_REPS {
        for (sys, reference, best) in &mut loops {
            let end = Tick(sys.current_tick.0 + TICKS);
            let start = Instant::now();
            sys.run_until(end);
            let elapsed = start.elapsed();
            assert_eq!(sys.current_tick, end);
            assert!(!sys.is_halted());
            for _ in reference.current_tick.0..end.0 {
                reference.step_one();
            }
            assert_eq!(reference.current_tick, end);
            assert!(!reference.is_halted());
            assert_eq!(sys.core0.cpu.r[0], reference.core0.cpu.r[0]);
            *best = best.max(TICKS as f64 / elapsed.as_secs_f64());
        }
    }
    let [(_, _, small), (_, _, large)] = loops;
    let ratio = large / small;
    println!("rp2040 24 KiB {large:.3e} / 4 KiB {small:.3e} ticks/sec = {ratio:.2}");
    perf_gate!(
        ratio >= 0.5,
        "large/small loop throughput {ratio:.2}, expected >= 0.5"
    );
}
