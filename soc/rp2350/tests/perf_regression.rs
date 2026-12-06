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
use essiun_rp_common::pio::block::PioBlock;
use essiun_rp2350::mpu::{ctrl, reg};
use essiun_rp2350::system::{CpuCore, Rp2350System};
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
    state.reg.set_pc(pc);
    state.reg.set_sp_main(0x2008_0000);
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
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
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
    perf_gate!(
        ratio >= 0.45,
        "rp2350 blink_sio at {:.1}% of baseline (>= 45% expected). \
         Did a peripheral land without an idle fast path?",
        ratio * 100.0
    );
    perf_gate!(
        actual >= floor_sps(25_000_000.0),
        "rp2350 blink_sio {actual:.3e} steps/sec below absolute floor. \
         R-2 baseline was ~4.7e7 (2026-06)."
    );
}

/// MPU configurations measured against the MPU-off blink_sio.
#[derive(Clone, Copy, Debug)]
enum MpuSetup {
    /// ENABLE | PRIVDEFENA, no regions: every (privileged) access walks the
    /// empty region list and falls back to the default map.
    NoHitPrivdefena,
    /// All 8 regions enabled; region 7 covers everything blink_sio
    /// touches (flash, SRAM, SIO), regions 0-6 miss.
    EightRegionsLastHits,
}

fn blink_sio_with_mpu(elf: &[u8], setup: MpuSetup) -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).expect("ELF load");
    let mpu = &mut sys.mpu0;
    mpu.write(reg::MAIR0, 0x44);
    match setup {
        MpuSetup::NoHitPrivdefena => {
            mpu.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
        }
        MpuSetup::EightRegionsLastHits => {
            for n in 0..7u32 {
                let base = 0xF000_0000 + n * 0x100;
                mpu.write(reg::RNR, n);
                mpu.write(reg::RBAR, base | 0b011); // RW any
                mpu.write(reg::RLAR, base | 1);
            }
            mpu.write(reg::RNR, 7);
            mpu.write(reg::RBAR, 0b010); // 0x0000_0000.., RW any, executable
            mpu.write(reg::RLAR, 0xDFFF_FFE0 | 1);
            mpu.write(reg::CTRL, ctrl::ENABLE);
        }
    }
    sys
}

/// Minimum MPU-on / MPU-off throughput ratio. In unoptimized debug builds
/// (what CI's `cargo test` runs) the region walk is relatively costlier and
/// the ratio is noisy (74-77% locally, 67% on a CI runner), so debug only
/// guards against a gross regression; the meaningful bound is release.
/// The fused core-0 loop (2026-11) removed fixed per-instruction cost from
/// both sides, so the region walk is a larger share: host insn/tick via
/// run_until went off 330 -> 198, no-hit 363 -> 224, 8 regions 407 -> 270
/// (ratio by instruction count 81% -> 73.5%). Wall-clock for 8 regions
/// ranged 66-101% across runs on a loaded host, so the release floor is
/// 60% instead of 70%. The per-instruction cost cuts (2026-11, round 2)
/// sped up the MPU-off path more than the region walk (pinned wall clock,
/// range over several runs on one loaded host: off 6.9e7 -> 8.3-9.3e7
/// steps/sec, 8 regions 4.7e7 -> 4.9-5.8e7; ratio 65-71% -> 60-67%, the
/// same numbers as DESIGN.md section 12), so the release floor is now 50%,
/// the same as the debug floor.
fn mpu_ratio_floor() -> f64 {
    0.50
}

/// blink_sio with the MPU enabled: the region walk must stay a modest
/// overhead over the MPU-off pass-through (measured 2026-11 on a quiet
/// host: off 2.68e7, no-hit + PRIVDEFENA 2.52e7, 8 regions 2.34e7).
#[test]
fn throughput_blink_sio_mpu_enabled_2m() {
    let _serial = serialize_perf_test();
    let Some(elf) = BLINK_SIO_ELF.as_ref() else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let off = measure_sps(
        || {
            let mut sys = Rp2350System::new();
            sys.load_elf(elf).expect("ELF load");
            sys
        },
        2_000_000,
    );
    for setup in [MpuSetup::NoHitPrivdefena, MpuSetup::EightRegionsLastHits] {
        let on = measure_sps(|| blink_sio_with_mpu(elf, setup), 2_000_000);
        let ratio = on / off;
        println!(
            "rp2350 blink_sio MPU {setup:?}: {on:.3e} steps/sec, {:.1}% of MPU off ({off:.3e}), \
             floor {:.2e}",
            ratio * 100.0,
            floor_sps(18_000_000.0)
        );
        let min_ratio = mpu_ratio_floor();
        perf_gate!(
            ratio >= min_ratio,
            "rp2350 blink_sio with MPU {setup:?} at {:.1}% of MPU off (>= {:.0}% expected)",
            ratio * 100.0,
            min_ratio * 100.0
        );
        perf_gate!(
            on >= floor_sps(18_000_000.0),
            "rp2350 blink_sio with MPU {setup:?} {on:.3e} steps/sec below absolute floor"
        );
    }
}

// ---------------------------------------------------------------------------
// Decode cache scenarios
// ---------------------------------------------------------------------------

/// `b.w to` (T4) placed at `from`.
fn encode_b_w(from: u32, to: u32) -> [u16; 2] {
    let imm = to.wrapping_sub(from.wrapping_add(4));
    let s = (imm >> 24) & 1;
    let j1 = !(((imm >> 23) & 1) ^ s) & 1;
    let j2 = !(((imm >> 22) & 1) ^ s) & 1;
    let hw1 = 0xF000 | (s << 10) | ((imm >> 12) & 0x3FF);
    let hw2 = 0x9000 | (j1 << 13) | (j2 << 11) | ((imm >> 1) & 0x7FF);
    [hw1 as u16, hw2 as u16]
}

/// Two 1023-instruction blocks in SRAM 8 KiB apart — exactly the decode
/// cache's span (`decode_cache::ENTRIES` halfwords), so every instruction
/// of one block shares its slot with the instruction at the same offset of
/// the other — each ending in a `b.w` to the other block. Block A is
/// `adds r0, #1`; block B is `adds r1, #1` when `thrash` (each slot
/// alternates between two encodings: every lookup misses) and `adds r0, #1`
/// otherwise (same encodings: every lookup after the first pass hits).
fn create_aliasing_blocks_system(thrash: bool) -> Rp2350System {
    const N: u32 = 1023;
    let a = 0x2000_0000u32;
    let b = a + 2 * essiun_rp2350::cpu::decode_cache::ENTRIES as u32;
    let mut sys = Rp2350System::new();
    for (base, op, next) in [
        (a, 0x3001u16, b),
        (b, if thrash { 0x3101 } else { 0x3001 }, a),
    ] {
        let mut code = vec![op; N as usize];
        code.extend_from_slice(&encode_b_w(base + 2 * N, next));
        let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
        sys.bus.sram_mut().load(base, &bytes);
    }
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("default arch is ARM/ARM");
    };
    state.reg.set_pc(a);
    state.reg.set_sp_main(0x2008_0000);
    sys
}

/// Minimum all-miss / all-hit steps/sec ratio. Release measured 2026-11
/// at ~80% wall-clock (~86% by x86 instructions per step: 584 hit, 677
/// miss); debug builds measured ~90%. The fused core-0 loop (2026-11) cut
/// the fixed cost shared by both: host insn/tick via run_until hit 345 ->
/// 215, miss 445 -> 308 (ratio by instruction count 78% -> 70%; wall clock
/// 54-62% on a loaded host), hence a 50% release floor. The per-instruction
/// cost cuts (2026-11, round 2) sped up the hit path more than the miss
/// path (wall clock on one host: hit 6.0e7 -> 8.3-9.3e7 steps/sec, miss
/// 3.5e7 -> 4.0e7; ratio 59% -> 43-49%), so the release floor is now 35%.
/// Both floors only catch a gross miss-path regression (e.g. a miss that
/// clears or reallocates).
fn decode_thrash_ratio_floor() -> f64 {
    if cfg!(debug_assertions) { 0.40 } else { 0.35 }
}

/// Decode cache thrash: identical instruction streams whose cache slots
/// either always miss (aliasing blocks with different encodings) or always
/// hit. The ratio bounds the miss penalty (decode + slot refill) relative
/// to the hit path, independent of machine speed.
///
/// Limits: both runs use the cache, so this neither compares the miss
/// path with the uncached executor (manual 2026-11: all-miss +6.3% x86
/// insn/step vs no cache; a miss path up to ~35% slower than that would
/// still pass) nor detects the cache being bypassed (the ratio would go
/// to ~1.0). The latter is covered by the unit test
/// `system::tests::decode_cache_is_filled_by_the_executor`.
#[test]
fn perf_decode_cache_thrash() {
    let _serial = serialize_perf_test();
    let hit = measure_sps(|| create_aliasing_blocks_system(false), 2_000_000);
    let miss = measure_sps(|| create_aliasing_blocks_system(true), 2_000_000);
    let ratio = miss / hit;
    println!(
        "rp2350 decode_cache_thrash: all-miss {miss:.3e} steps/sec, {:.1}% of all-hit ({hit:.3e})",
        ratio * 100.0
    );
    let min_ratio = decode_thrash_ratio_floor();
    perf_gate!(
        ratio >= min_ratio,
        "rp2350 decode cache all-miss at {:.1}% of all-hit (>= {:.0}% expected). \
         Check the miss path of cpu::decode_cache.",
        ratio * 100.0,
        min_ratio * 100.0
    );
    perf_gate!(
        miss >= floor_sps(15_000_000.0),
        "rp2350 decode_cache_thrash {miss:.3e} steps/sec below absolute floor"
    );
}

static DUALCORE_IDLE_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_m33_asm(MANIFEST_DIR, "dualcore_idle"));
static ARITH_LOOP_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_m33_c(MANIFEST_DIR, "arith_loop"));

/// Best-of-[`PERF_REPS`] ticks/sec of `elf` after a 100k-tick boot (core 1
/// launched), driven by `step_one` (`batched == false`) or one `run_until`.
fn measure_elf_sps(elf: &[u8], steps: u64, batched: bool) -> f64 {
    let mut best = 0.0f64;
    for _ in 0..PERF_REPS {
        let mut sys = Rp2350System::new();
        sys.load_elf(elf).expect("ELF load");
        sys.run_until(Tick(100_000));
        let t0 = Instant::now();
        if batched {
            sys.run_until(Tick(100_000 + steps));
        } else {
            for _ in 0..steps {
                sys.step_one();
            }
        }
        let dt = t0.elapsed();
        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        best = best.max(steps as f64 / dt.as_secs_f64());
    }
    best
}

/// Dual-core batch path: `run_until` on dualcore_idle (both cores on
/// `b .`, batched in lockstep: core 0 then core 1 every tick, settle
/// skipped) against `step_one`. Host x86 instruction counts give ~1.30x
/// (DESIGN.md §12); wall clock measured 1.17-1.22x (release and debug,
/// 2026-11). The gate sits well below that so host noise does not flake
/// it, and trips if dual-core windows stop opening (the ratio then drops
/// to ~1.0); `batch_equivalence.rs` (`dual_core_batch_path_is_taken`)
/// checks the batched tick count deterministically.
#[test]
fn batch_gain_dualcore_idle() {
    let _serial = serialize_perf_test();
    let Some(elf) = DUALCORE_IDLE_ELF.as_ref() else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let steps = 1_000_000;
    let per_tick = measure_elf_sps(elf, steps, false);
    let batched = measure_elf_sps(elf, steps, true);
    let gain = batched / per_tick;
    let min_gain = 1.05;
    println!(
        "rp2350 batch_gain_dualcore_idle: run_until {batched:.3e} / step_one {per_tick:.3e} \
         = {gain:.2}x, threshold >= {min_gain:.2}x (asserted in release only)"
    );
    // Debug wall clock is not a usable signal on shared CI runners: it
    // measured 1.18-1.23x locally but 0.86x once on CI (5d7e245). The
    // batched path itself is pinned deterministically by
    // `batch_equivalence.rs::dual_core_batch_path_is_taken`.
    perf_gate!(
        gain >= min_gain,
        "run_until is only {gain:.2}x step_one on dualcore_idle, expected >= {min_gain}x. \
         Check: cpu_only_window refusals with core 1 running, batch per-tick work."
    );
}

/// The core-0 fused loop must retain a substantial gain on SRAM and stack traffic.
#[test]
fn batch_gain_arith_loop() {
    let _serial = serialize_perf_test();
    let Some(elf) = ARITH_LOOP_ELF.as_ref() else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let steps = 1_000_000;
    let mut per_tick = 0.0_f64;
    let mut batched = 0.0_f64;
    for _ in 0..PERF_REPS {
        let mut sys = Rp2350System::new();
        sys.load_elf(elf).expect("ELF load");
        sys.run_until(Tick(100_000));
        let start = Instant::now();
        for _ in 0..steps {
            sys.step_one();
        }
        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        per_tick = per_tick.max(steps as f64 / start.elapsed().as_secs_f64());

        let mut sys = Rp2350System::new();
        sys.load_elf(elf).expect("ELF load");
        sys.run_until(Tick(100_000));
        let fused_before = sys.fused_ticks();
        let start = Instant::now();
        sys.run_until(Tick(100_000 + steps));
        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        assert!(sys.fused_ticks() > fused_before, "fused loop did not run");
        batched = batched.max(steps as f64 / start.elapsed().as_secs_f64());
    }
    let gain = batched / per_tick;
    // Debug builds run the fused loop's per-iteration consistency
    // debug_asserts, which eat most of the gain (CI measured 1.15x), so
    // the debug floor only catches a gross regression; `fused_ticks()`
    // above already proves the fused path ran. Release keeps 1.50x.
    let min_gain = if cfg!(debug_assertions) { 1.05 } else { 1.50 };
    println!(
        "rp2350 batch_gain_arith_loop: run_until {batched:.3e} / step_one {per_tick:.3e} = {gain:.2}x, threshold >= {min_gain:.2}x"
    );
    perf_gate!(
        gain >= min_gain,
        "arith_loop fused gain {gain:.2}x below {min_gain:.2}x"
    );
}

fn inline_pio_loop_system() -> Rp2350System {
    let mut sys = create_nop_loop_system();
    sys.periph.io_bank0.write(0x4002_8004 + 25 * 8, 6);
    let pio: &mut PioBlock = &mut sys.periph.pio0;
    pio.instr_mem[..3].copy_from_slice(&[0xE081, 0xE001, 0xE000]);
    pio.sm_config[0].set_base = 25;
    pio.sm_config[0].set_count = 1;
    pio.sm_config[0].in_base = 25;
    pio.sm_config[0].out_base = 25;
    pio.sm_config[0].wrap_top = 2;
    pio.clkdiv[0].int = 1;
    pio.set_ctrl(1, Tick(0));
    sys
}

/// Active PIO0 must retain the fused core-0 window. Host instructions per tick
/// were 621.7 for `step_one` and 340.4 for `run_until` (1.83x); before the
/// fused-PIO change, `run_until` used 599.3 (~1.2x vs `step_one`). Release
/// wall clock measured 1.81-1.83x here; debug measured 1.23-1.25x.
#[test]
fn batch_gain_inline_pio() {
    let _serial = serialize_perf_test();
    let steps = 1_000_000;
    let mut per_tick = 0.0_f64;
    let mut batched = 0.0_f64;
    for _ in 0..PERF_REPS {
        let mut sys = inline_pio_loop_system();
        let start = Instant::now();
        for _ in 0..steps {
            sys.step_one();
        }
        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        per_tick = per_tick.max(steps as f64 / start.elapsed().as_secs_f64());

        let mut sys = inline_pio_loop_system();
        let start = Instant::now();
        sys.run_until(Tick(steps));
        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        assert!(sys.fused_ticks() > steps / 2, "inline PIO did not fuse");
        batched = batched.max(steps as f64 / start.elapsed().as_secs_f64());
    }
    let gain = batched / per_tick;
    let min_gain = if cfg!(debug_assertions) { 1.10 } else { 1.45 };
    println!(
        "rp2350 batch_gain_inline_pio: run_until {batched:.3e} / step_one {per_tick:.3e} = {gain:.2}x, threshold >= {min_gain:.2}x"
    );
    perf_gate!(
        gain >= min_gain,
        "inline PIO fused gain {gain:.2}x below {min_gain:.2}x"
    );
}
