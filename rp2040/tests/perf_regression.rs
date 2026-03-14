//! Performance regression tests.
//!
//! These tests ensure emulation throughput doesn't regress below acceptable
//! thresholds. They use generous time budgets (2-5x measured performance) to
//! avoid flaky failures on slow CI machines while still catching major
//! regressions.
//!
//! Run with: `cargo test --release -p essiun-rp2040 --test perf_regression`
//! (debug builds are expected to be much slower and may fail these thresholds)

use essiun_core::time::{Tick, TickDelta};
use essiun_rp2040::system::Rp2040System;
use std::time::Instant;

const BLINK_SIMPLE_ELF: &[u8] = include_bytes!("firmware/blink_simple.elf");

fn create_system(elf: &[u8]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("failed to load ELF");
    sys
}

/// 100k steps of blink_simple must complete within 50ms (release).
/// Current measured: ~4.5ms. Budget is ~10x to avoid CI flakes.
#[test]
fn throughput_100k_steps() {
    let mut sys = create_system(BLINK_SIMPLE_ELF);
    let budget = std::time::Duration::from_millis(50);

    let start = Instant::now();
    sys.run_until(Tick::ZERO + TickDelta(100_000));
    let elapsed = start.elapsed();

    assert!(
        elapsed < budget,
        "100k steps took {elapsed:?}, exceeding budget of {budget:?}. \
         Possible performance regression."
    );
}

/// 1M steps of blink_simple must complete within 500ms (release).
/// Current measured: ~45ms. Budget is ~10x to avoid CI flakes.
#[test]
fn throughput_1m_steps() {
    let mut sys = create_system(BLINK_SIMPLE_ELF);
    let budget = std::time::Duration::from_millis(500);

    let start = Instant::now();
    sys.run_until(Tick::ZERO + TickDelta(1_000_000));
    let elapsed = start.elapsed();

    assert!(
        elapsed < budget,
        "1M steps took {elapsed:?}, exceeding budget of {budget:?}. \
         Possible performance regression."
    );
}

/// Minimum throughput: at least 5M steps/sec (release).
/// Current measured: ~24M steps/sec. Threshold is ~5x safety margin.
#[test]
fn minimum_steps_per_second() {
    let steps = 1_000_000u64;
    let mut sys = create_system(BLINK_SIMPLE_ELF);

    let start = Instant::now();
    sys.run_until(Tick::ZERO + TickDelta(steps));
    let elapsed = start.elapsed();

    let steps_per_sec = steps as f64 / elapsed.as_secs_f64();
    let min_threshold = 5_000_000.0; // 5M steps/sec

    assert!(
        steps_per_sec > min_threshold,
        "Throughput {:.2}M steps/sec is below minimum {:.2}M steps/sec. \
         Possible performance regression.",
        steps_per_sec / 1e6,
        min_threshold / 1e6,
    );
}
