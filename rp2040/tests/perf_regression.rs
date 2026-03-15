//! Performance regression tests.
//!
//! These tests ensure emulation throughput doesn't regress below acceptable
//! thresholds. Thresholds are profile-aware: release builds use tight budgets,
//! debug builds use relaxed ones (~20x looser).
//!
//! Each optimization has a corresponding scenario test that exercises the
//! specific fast-path. If a future change disables that optimization,
//! the test will catch the regression.
//!
//! Run with: `cargo test --release -p essiun-rp2040 --test perf_regression`
//!       or: `cargo test -p essiun-rp2040 --test perf_regression` (debug, relaxed thresholds)

use essiun_core::time::{Tick, TickDelta};
use essiun_rp2040::system::Rp2040System;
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

/// Measure steps/sec for a given firmware and step count.
fn measure_steps_per_sec(elf: &[u8], steps: u64) -> f64 {
    let mut sys = create_system(elf);
    let start = Instant::now();
    sys.run_until(Tick::ZERO + TickDelta(steps));
    let elapsed = start.elapsed();
    steps as f64 / elapsed.as_secs_f64()
}

/// Minimum steps/sec threshold with debug/release awareness.
/// Release thresholds are set at ~3x below measured to allow for CI variance.
fn min_sps(release_sps: f64) -> f64 {
    if cfg!(debug_assertions) {
        release_sps / 20.0
    } else {
        release_sps
    }
}

// ---------------------------------------------------------------------------
// Overall throughput (catches large regressions)
// ---------------------------------------------------------------------------

/// blink_simple 100k steps: idle peripherals hot path.
/// Measured: ~2.3ms (release). Threshold: ~10ms.
#[test]
fn throughput_blink_simple_100k() {
    let steps = 100_000u64;
    let sps = measure_steps_per_sec(BLINK_SIMPLE_ELF, steps);
    let threshold = min_sps(10_000_000.0); // 10M steps/sec (~100ns/step)

    assert!(
        sps > threshold,
        "blink_simple 100k: {:.1}M steps/sec < {:.1}M threshold. \
         Possible performance regression.",
        sps / 1e6,
        threshold / 1e6,
    );
}

/// blink_simple 1M steps: sustained throughput.
/// Measured: ~20ms (release). Threshold: ~15M steps/sec.
#[test]
fn throughput_blink_simple_1m() {
    let steps = 1_000_000u64;
    let sps = measure_steps_per_sec(BLINK_SIMPLE_ELF, steps);
    let threshold = min_sps(15_000_000.0); // 15M steps/sec

    assert!(
        sps > threshold,
        "blink_simple 1M: {:.1}M steps/sec < {:.1}M threshold. \
         Possible performance regression.",
        sps / 1e6,
        threshold / 1e6,
    );
}

// ---------------------------------------------------------------------------
// Per-optimization scenario tests
//
// Each test exercises a specific fast-path optimization.
// If the optimization regresses, this specific test will fail.
// ---------------------------------------------------------------------------

/// Idle peripherals: PIO inactive, DMA inactive, Timer no alarms, no IRQs.
/// This is the most common hot path — exercises gpio_dirty skip, all idle
/// peripheral guards (PIO active_sm_count, DMA active_count, Timer armed==0),
/// IRQ settle skips (Timer/DMA/PIO has_irq_enabled), NVIC pending guard.
///
/// Measured: ~48M steps/sec (~20ns/step). Threshold: 15M steps/sec.
#[test]
fn perf_idle_peripherals() {
    let sps = measure_steps_per_sec(BLINK_SIMPLE_ELF, 500_000);
    let threshold = min_sps(15_000_000.0);

    assert!(
        sps > threshold,
        "idle peripherals: {:.1}M steps/sec < {:.1}M threshold. \
         Check: gpio_dirty, PIO/DMA/Timer idle skips, IRQ settle guards.",
        sps / 1e6,
        threshold / 1e6,
    );
}

/// Active Timer with IRQs: Timer alarm armed + INTE enabled.
/// Exercises Timer next_due computation, timer IRQ settling, NVIC pending check.
/// Slower than idle because timer settle and IRQ dispatch actually run.
///
/// Measured: TBD. Threshold set conservatively.
#[test]
fn perf_timer_irq_active() {
    let sps = measure_steps_per_sec(TIMER_IRQ_ELF, 100_000);
    let threshold = min_sps(3_000_000.0); // 3M steps/sec

    assert!(
        sps > threshold,
        "timer_irq: {:.1}M steps/sec < {:.1}M threshold. \
         Check: Timer next_due, settle_timer_irqs, NVIC check_pending.",
        sps / 1e6,
        threshold / 1e6,
    );
}

/// Active PIO: SM enabled, executing instructions every cycle.
/// Exercises PIO active_sm_count > 0 path, PIO step, gpio_dirty set.
/// Slower than idle because PIO step and GPIO resolve actually run.
///
/// Measured: TBD. Threshold set conservatively.
#[test]
fn perf_pio_active() {
    let sps = measure_steps_per_sec(PIO_BLINK_ELF, 100_000);
    let threshold = min_sps(2_000_000.0); // 2M steps/sec

    assert!(
        sps > threshold,
        "pio_blink: {:.1}M steps/sec < {:.1}M threshold. \
         Check: PIO active_sm_count, step, gpio_dirty resolve.",
        sps / 1e6,
        threshold / 1e6,
    );
}

/// Active DMA: channel transferring data.
/// Exercises DMA active_count > 0 path, step_dma, bus read/write.
///
/// Measured: TBD. Threshold set conservatively.
#[test]
fn perf_dma_active() {
    let sps = measure_steps_per_sec(DMA_MEMCPY_ELF, 100_000);
    let threshold = min_sps(2_000_000.0); // 2M steps/sec

    assert!(
        sps > threshold,
        "dma_memcpy: {:.1}M steps/sec < {:.1}M threshold. \
         Check: DMA active_count, step_dma, bus access.",
        sps / 1e6,
        threshold / 1e6,
    );
}
