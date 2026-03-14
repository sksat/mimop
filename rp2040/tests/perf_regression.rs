//! Performance regression tests.
//!
//! These tests ensure emulation throughput doesn't regress below acceptable
//! thresholds. Thresholds are profile-aware: release builds use tight budgets,
//! debug builds use relaxed ones (~20x looser).
//!
//! Run with: `cargo test -p essiun-rp2040 --test perf_regression`
//!       or: `cargo test --release -p essiun-rp2040 --test perf_regression`

use essiun_core::time::{Tick, TickDelta};
use essiun_rp2040::system::Rp2040System;
use std::time::Instant;

const BLINK_SIMPLE_ELF: &[u8] = include_bytes!("firmware/blink_simple.elf");

fn create_system(elf: &[u8]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("failed to load ELF");
    sys
}

/// Budget multiplier: debug builds get 20x more headroom.
fn budget_ms(release_ms: u64) -> std::time::Duration {
    if cfg!(debug_assertions) {
        std::time::Duration::from_millis(release_ms * 20)
    } else {
        std::time::Duration::from_millis(release_ms)
    }
}

/// Minimum steps/sec threshold: debug builds use a much lower bar.
fn min_steps_per_sec() -> f64 {
    if cfg!(debug_assertions) {
        250_000.0 // 0.25M steps/sec
    } else {
        5_000_000.0 // 5M steps/sec
    }
}

/// 100k steps of blink_simple.
/// Release measured: ~4.5ms, budget: 50ms.
/// Debug budget: 1000ms.
#[test]
fn throughput_100k_steps() {
    let mut sys = create_system(BLINK_SIMPLE_ELF);
    let budget = budget_ms(50);

    let start = Instant::now();
    sys.run_until(Tick::ZERO + TickDelta(100_000));
    let elapsed = start.elapsed();

    assert!(
        elapsed < budget,
        "100k steps took {elapsed:?}, exceeding budget of {budget:?}. \
         Possible performance regression."
    );
}

/// 1M steps of blink_simple.
/// Release measured: ~45ms, budget: 500ms.
/// Debug budget: 10000ms.
#[test]
fn throughput_1m_steps() {
    let mut sys = create_system(BLINK_SIMPLE_ELF);
    let budget = budget_ms(500);

    let start = Instant::now();
    sys.run_until(Tick::ZERO + TickDelta(1_000_000));
    let elapsed = start.elapsed();

    assert!(
        elapsed < budget,
        "1M steps took {elapsed:?}, exceeding budget of {budget:?}. \
         Possible performance regression."
    );
}

/// Minimum throughput check.
/// Release: at least 5M steps/sec (measured ~24M).
/// Debug: at least 0.25M steps/sec.
#[test]
fn minimum_steps_per_second() {
    let steps = 1_000_000u64;
    let mut sys = create_system(BLINK_SIMPLE_ELF);

    let start = Instant::now();
    sys.run_until(Tick::ZERO + TickDelta(steps));
    let elapsed = start.elapsed();

    let steps_per_sec = steps as f64 / elapsed.as_secs_f64();
    let threshold = min_steps_per_sec();

    assert!(
        steps_per_sec > threshold,
        "Throughput {:.2}M steps/sec is below minimum {:.2}M steps/sec. \
         Possible performance regression.",
        steps_per_sec / 1e6,
        threshold / 1e6,
    );
}
