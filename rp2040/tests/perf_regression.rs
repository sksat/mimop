//! Performance regression tests.
//!
//! Thresholds use two layers:
//! 1. **Ratio-based**: relative to a baseline run (`B .` infinite loop) so
//!    thresholds scale with machine speed automatically.
//! 2. **Absolute floor**: a minimum steps/sec that must be met regardless of
//!    baseline, as a sanity check against catastrophic regressions.
//!
//! Run with: `cargo test --release -p essiun-rp2040 --test perf_regression`
//!       or: `cargo test -p essiun-rp2040 --test perf_regression` (debug, relaxed floors)

use essiun_core::time::{Tick, TickDelta};
use essiun_rp2040::system::Rp2040System;
use std::sync::OnceLock;
use std::time::Instant;

const BLINK_SIMPLE_ELF: &[u8] = include_bytes!("firmware/blink_simple.elf");
const TIMER_IRQ_ELF: &[u8] = include_bytes!("firmware/timer_irq.elf");
const PIO_BLINK_ELF: &[u8] = include_bytes!("firmware/pio_blink.elf");
const DMA_MEMCPY_ELF: &[u8] = include_bytes!("firmware/dma_memcpy.elf");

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
    sys.cpu.pc = pc;
    sys.cpu.sp_main = 0x2004_2000;
    sys
}

/// Measure steps/sec for a given firmware and step count.
fn measure_steps_per_sec(elf: &[u8], steps: u64) -> f64 {
    let mut sys = create_system(elf);
    let start = Instant::now();
    sys.run_until(Tick::ZERO + TickDelta(steps));
    let elapsed = start.elapsed();
    steps as f64 / elapsed.as_secs_f64()
}

// ---------------------------------------------------------------------------
// Baseline calibration
// ---------------------------------------------------------------------------

const BASELINE_STEPS: u64 = 500_000;

/// Cached baseline steps/sec. Computed once, reused across all tests.
fn baseline_sps() -> f64 {
    static BASELINE: OnceLock<f64> = OnceLock::new();
    *BASELINE.get_or_init(|| {
        // Warmup run to stabilize caches
        let mut warmup = create_nop_loop_system();
        warmup.run_until(Tick::ZERO + TickDelta(100_000));

        // Actual measurement
        let mut sys = create_nop_loop_system();
        let start = Instant::now();
        sys.run_until(Tick::ZERO + TickDelta(BASELINE_STEPS));
        let elapsed = start.elapsed();
        BASELINE_STEPS as f64 / elapsed.as_secs_f64()
    })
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
    let baseline = baseline_sps();
    let actual_ratio = actual_sps / baseline;
    let floor = floor_sps(abs_floor);

    assert!(
        actual_ratio >= min_ratio,
        "{name}: {actual_sps:.1e} steps/sec = {:.1}% of baseline ({baseline:.1e}), \
         expected >= {:.1}%. {hint}",
        actual_ratio * 100.0,
        min_ratio * 100.0,
    );
    assert!(
        actual_sps >= floor,
        "{name}: {actual_sps:.1e} steps/sec below absolute floor {floor:.1e}. {hint}",
    );
}

// ---------------------------------------------------------------------------
// Overall throughput
// ---------------------------------------------------------------------------

/// blink_simple 100k steps.
#[test]
fn throughput_blink_simple_100k() {
    let sps = measure_steps_per_sec(BLINK_SIMPLE_ELF, 100_000);
    assert_perf(
        "blink_simple_100k",
        sps,
        0.30,
        5_000_000.0, // 5M steps/sec absolute floor
        "Check: overall emulation throughput.",
    );
}

/// blink_simple 1M steps: sustained throughput.
#[test]
fn throughput_blink_simple_1m() {
    let sps = measure_steps_per_sec(BLINK_SIMPLE_ELF, 1_000_000);
    assert_perf(
        "blink_simple_1m",
        sps,
        0.30,
        5_000_000.0,
        "Check: sustained throughput, possible cache effects.",
    );
}

// ---------------------------------------------------------------------------
// Per-optimization scenario tests
// ---------------------------------------------------------------------------

/// Idle peripherals: PIO inactive, DMA inactive, Timer no alarms, no IRQs.
/// Exercises gpio_dirty skip, all idle peripheral guards, IRQ settle skips.
#[test]
fn perf_idle_peripherals() {
    let sps = measure_steps_per_sec(BLINK_SIMPLE_ELF, 500_000);
    assert_perf(
        "idle_peripherals",
        sps,
        0.30,
        5_000_000.0,
        "Check: gpio_dirty, PIO/DMA/Timer idle skips, IRQ settle guards.",
    );
}

/// Active Timer with IRQs.
/// Exercises Timer next_due, settle_timer_irqs, NVIC pending check.
#[test]
fn perf_timer_irq_active() {
    let sps = measure_steps_per_sec(TIMER_IRQ_ELF, 100_000);
    assert_perf(
        "timer_irq",
        sps,
        0.05,
        500_000.0, // 500k steps/sec absolute floor
        "Check: Timer next_due, settle_timer_irqs, NVIC check_pending.",
    );
}

/// Active PIO: SM enabled, executing instructions every cycle.
/// Exercises PIO active_sm_count > 0 path, PIO step, gpio_dirty set.
#[test]
fn perf_pio_active() {
    let sps = measure_steps_per_sec(PIO_BLINK_ELF, 100_000);
    assert_perf(
        "pio_blink",
        sps,
        0.05,
        500_000.0,
        "Check: PIO active_sm_count, step, gpio_dirty resolve.",
    );
}

/// Active DMA: channel transferring data.
/// Exercises DMA active_count > 0 path, step_dma, bus read/write.
#[test]
fn perf_dma_active() {
    let sps = measure_steps_per_sec(DMA_MEMCPY_ELF, 100_000);
    assert_perf(
        "dma_memcpy",
        sps,
        0.05,
        500_000.0,
        "Check: DMA active_count, step_dma, bus access.",
    );
}
