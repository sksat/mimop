//! RP2350 performance regression tests (R-2 vertical-slice baseline).
//!
//! Mirrors the rp2040 suite's two-layer thresholds:
//! 1. **Ratio-based**: relative to a `B .` infinite-loop baseline, scaling
//!    with machine speed.
//! 2. **Absolute floor**: a minimum steps/sec sanity check.
//!
//! Baseline recorded when the R-2 slice landed (2026-06): blink_sio ran at
//! ~46.6M steps/s — on par with the heavily-optimized rp2040 *because the
//! slice has no NVIC/TIMER/DMA/PIO stepping and no decode cache yet*. As
//! later R-steps add peripherals, this gate is what tells us when the
//! rp2040-style fast paths (idle skip, decode cache) need porting.
//!
//! Tests in this binary are serialized via a Mutex (overlapping
//! measurements squeeze each other); other binaries may still run in
//! parallel under `cargo test --workspace`, so thresholds stay
//! conservative.

use essiun_core::time::Tick;
use essiun_rp2350::system::{CpuCore, Rp2350System};
use essiun_testkit::firmware;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Instant;

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

static BLINK_SIO_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_m33_asm(MANIFEST_DIR, "blink_sio"));

static PERF_SERIAL: Mutex<()> = Mutex::new(());

fn serialize_perf_test() -> MutexGuard<'static, ()> {
    PERF_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

const PERF_REPS: usize = 3;

/// `B .` (0xE7FE) infinite loop in SRAM: pure fetch+decode+execute.
fn create_nop_loop_system() -> Rp2350System {
    let mut sys = Rp2350System::new();
    let pc = 0x2000_0000u32;
    sys.bus.sram_mut().load(pc, &0xE7FEu16.to_le_bytes());
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("default arch is ARM/ARM");
    };
    state.reg.pc = pc;
    state.reg.sp_main = 0x2008_0000;
    sys
}

fn measure_sps(mut make: impl FnMut() -> Rp2350System, steps: u64) -> f64 {
    // Warmup to stabilize caches.
    let mut warmup = make();
    warmup.run_until(Tick(steps.max(100_000) / 5));

    let mut best = 0.0f64;
    for _ in 0..PERF_REPS {
        let mut sys = make();
        let t0 = Instant::now();
        sys.run_until(Tick(steps));
        let dt = t0.elapsed();
        assert!(
            !sys.is_halted(),
            "halted during measurement: {:?}",
            sys.halt_reason()
        );
        best = best.max(steps as f64 / dt.as_secs_f64());
    }
    best
}

/// Debug builds are ~20x slower; relax the floor accordingly (same policy
/// as the rp2040 suite).
fn floor_sps(release_sps: f64) -> f64 {
    if cfg!(debug_assertions) {
        release_sps / 20.0
    } else {
        release_sps
    }
}

#[test]
fn throughput_blink_sio_2m() {
    let _serial = serialize_perf_test();
    let Some(elf) = BLINK_SIO_ELF.as_ref() else {
        eprintln!("skipping: arm-none-eabi toolchain not available");
        return;
    };

    let baseline = measure_sps(create_nop_loop_system, 2_000_000);
    let actual = measure_sps(
        || {
            let mut sys = Rp2350System::new();
            sys.load_elf(elf).expect("ELF load");
            sys
        },
        2_000_000,
    );

    let ratio = actual / baseline;
    println!(
        "rp2350 blink_sio: {actual:.3e} steps/sec, {:.1}% of baseline ({baseline:.3e}), \
         floor {:.2e}",
        ratio * 100.0,
        floor_sps(25_000_000.0)
    );
    // The blink loop is SIO writes + delay spin — should stay close to the
    // pure-loop baseline while the slice has no peripheral stepping.
    assert!(
        ratio >= 0.45,
        "rp2350 blink_sio at {:.1}% of baseline (>= 45% expected). \
         Did a peripheral land without an idle fast path?",
        ratio * 100.0
    );
    assert!(
        actual >= floor_sps(25_000_000.0),
        "rp2350 blink_sio {actual:.3e} steps/sec below absolute floor. \
         R-2 baseline was ~4.7e7 (2026-06)."
    );
}
