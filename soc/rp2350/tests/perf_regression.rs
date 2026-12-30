//! RP2350 wall-clock gates are enforced in release builds only.
//! MPU and decode measurements use `step_one` to exclude delay-loop
//! fast-forwarding and the fused block cache. Batch tests compare
//! `run_until` with `step_one` on the same workload. The block cache
//! overflow gate compares two working sets under `run_until` alone.
//! Set `MIMOP_PERF_RATIO_ONLY=1` to report host-dependent steps/sec floors
//! without enforcing them. Release ratio and gain gates still apply.
//!
//! `blink_sio` itself has no gate here: `perf/icount` measures both drivers.
//! Its Ir comparison (0.5%) only warns in CI today; only its path guards block.

use mimop_core::time::Tick;
use mimop_rp_common::pio::block::PioBlockV1 as PioBlock;
use mimop_rp2350::mpu::{ctrl, reg};
use mimop_rp2350::system::{CpuCore, Rp2350System};
use mimop_testkit::firmware;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Instant;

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

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

static BLINK_SIO_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| firmware::build_m33_asm(MANIFEST_DIR, "blink_sio"));

static PERF_SERIAL: Mutex<()> = Mutex::new(());

fn serialize_perf_test() -> MutexGuard<'static, ()> {
    PERF_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

const PERF_REPS: usize = 5;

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

/// Interleaving gives both sides of a ratio a chance to avoid transient load.
fn measure_step_one_pair(
    baseline: impl Fn() -> Rp2350System,
    scenario: impl Fn() -> Rp2350System,
    steps: u64,
) -> (f64, f64) {
    let measure = |mut sys: Rp2350System, count: u64| {
        let start = Instant::now();
        for _ in 0..count {
            sys.step_one();
        }
        let elapsed = start.elapsed();
        assert!(
            !sys.is_halted(),
            "halted during measurement: {:?}",
            sys.halt_reason()
        );
        count as f64 / elapsed.as_secs_f64()
    };

    let warmup = steps.max(100_000) / 5;
    measure(baseline(), warmup);
    measure(scenario(), warmup);
    let mut best_baseline = 0.0_f64;
    let mut best_scenario = 0.0_f64;
    for _ in 0..PERF_REPS {
        best_baseline = best_baseline.max(measure(baseline(), steps));
        best_scenario = best_scenario.max(measure(scenario(), steps));
    }
    (best_baseline, best_scenario)
}

fn ratio_only() -> bool {
    std::env::var("MIMOP_PERF_RATIO_ONLY").as_deref() == Ok("1")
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

/// Bound the cost of MPU region checks relative to MPU-off `blink_sio`.
/// Release throughput in 2026-12 was about 90% with PRIVDEFENA and
/// 75% with eight regions enabled.
#[test]
fn throughput_blink_sio_mpu_enabled_2m() {
    let _serial = serialize_perf_test();
    let Some(elf) = BLINK_SIO_ELF.as_ref() else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    for (setup, min_ratio, floor) in [
        (MpuSetup::NoHitPrivdefena, 0.55, 16_000_000.0),
        (MpuSetup::EightRegionsLastHits, 0.50, 13_000_000.0),
    ] {
        let (off, on) = measure_step_one_pair(
            || {
                let mut sys = Rp2350System::new();
                sys.load_elf(elf).expect("ELF load");
                sys
            },
            || blink_sio_with_mpu(elf, setup),
            2_000_000,
        );
        let ratio = on / off;
        println!(
            "rp2350 blink_sio MPU {setup:?}: {on:.3e} steps/sec, {:.1}% of MPU off ({off:.3e}), \
             floor {:.2e}",
            ratio * 100.0,
            floor_sps(floor)
        );
        perf_gate!(
            ratio >= min_ratio,
            "rp2350 blink_sio with MPU {setup:?} at {:.1}% of MPU off (>= {:.0}% expected)",
            ratio * 100.0,
            min_ratio * 100.0
        );
        perf_gate!(
            ratio_only() || on >= floor_sps(floor),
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

/// `bl to` placed at `from`.
fn encode_bl(from: u32, to: u32) -> [u16; 2] {
    let [hw1, hw2] = encode_b_w(from, to);
    [hw1, hw2 | 0x4000]
}

fn load_loop(code: &[u16]) -> Rp2350System {
    let mut sys = create_nop_loop_system();
    let bytes: Vec<_> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    sys.bus.sram_mut().load(0x2000_0000, &bytes);
    sys
}

/// `n` adds and a jump back.
fn straight_loop(n: usize) -> Vec<u16> {
    let pc = 0x2000_0000;
    let mut code = vec![0x3001u16; n];
    code.extend(encode_b_w(pc + 2 * n as u32, pc));
    code
}

/// `n` calls, each to its own `adds; bx lr`, and a jump back.
fn call_loop(n: u32) -> Vec<u16> {
    let pc = 0x2000_0000;
    let funcs = pc + 4 * (n + 1);
    let mut code: Vec<_> = (0..n)
        .flat_map(|i| encode_bl(pc + 4 * i, funcs + 4 * i))
        .collect();
    code.extend(encode_b_w(pc + 4 * n, pc));
    code.extend([0x3001, 0x4770].repeat(n as usize));
    code
}

/// Warm past the initial build credit so repeated replacement dominates
/// the overflow case if automatic builds are unbounded. Long blocks bound
/// the cost of builds, and short functions the cost of failed attempts.
#[test]
fn perf_block_cache_overflow() {
    let _serial = serialize_perf_test();
    const TICKS: u64 = 2_000_000;
    let measure = |sys: &mut Rp2350System| {
        let end = Tick(sys.current_tick().0 + TICKS);
        let start = Instant::now();
        sys.run_until(end);
        let elapsed = start.elapsed();
        assert_eq!(sys.current_tick(), end);
        assert!(!sys.is_halted());
        TICKS as f64 / elapsed.as_secs_f64()
    };
    for (shape, small, large, floor) in [
        ("straight", straight_loop(1000), straight_loop(40_000), 0.35),
        ("calls", call_loop(100), call_loop(1536), 0.2),
    ] {
        let mut small = load_loop(&small);
        let mut large = load_loop(&large);
        small.run_until(Tick(TICKS));
        large.run_until(Tick(TICKS));
        let mut fit = 0.0_f64;
        let mut overflow = 0.0_f64;
        for _ in 0..PERF_REPS {
            fit = fit.max(measure(&mut small));
            overflow = overflow.max(measure(&mut large));
        }
        let ratio = overflow / fit;
        println!(
            "rp2350 block cache overflow ({shape}) {overflow:.3e} / fit {fit:.3e} ticks/sec = {ratio:.2}"
        );
        perf_gate!(
            ratio >= floor,
            "block cache overflow/fit ({shape}) {ratio:.2}, expected >= {floor}"
        );
    }
}

/// Two blocks of 1023 adds in SRAM, exactly the decode cache's span
/// (`decode_cache::ENTRIES` halfwords) apart, so every instruction
/// of one block shares its slot with the instruction at the same offset of
/// the other — each ending in a `b.w` to the other block. Block A is
/// `adds r0, #1`; block B is `adds r1, #1` when `thrash` (each slot
/// alternates between two encodings: every lookup misses) and `adds r0, #1`
/// otherwise (matching adds hit after warmup). The branches differ in both runs.
fn create_aliasing_blocks_system(thrash: bool) -> Rp2350System {
    const N: u32 = 1023;
    let a = 0x2000_0000u32;
    let b = a + 2 * mimop_rp2350::cpu::decode_cache::ENTRIES as u32;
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

/// Bound decode and refill cost relative to a cache hit. Miss throughput
/// was about 60% of hit throughput in release (2026-12).
///
/// Both streams use the cache, so this ratio cannot measure uncached
/// execution or detect cache bypass. `decode_cache_is_filled_by_the_executor`
/// checks that the executor populates the cache.
#[test]
fn perf_decode_cache_thrash() {
    let _serial = serialize_perf_test();
    let (hit, miss) = measure_step_one_pair(
        || create_aliasing_blocks_system(false),
        || create_aliasing_blocks_system(true),
        2_000_000,
    );
    let floor = floor_sps(10_000_000.0);
    let ratio = miss / hit;
    println!(
        "rp2350 decode_cache_thrash: all-miss {miss:.3e} steps/sec, {:.1}% of all-hit ({hit:.3e}), floor {floor:.2e}",
        ratio * 100.0
    );
    let min_ratio = 0.40;
    perf_gate!(
        ratio >= min_ratio,
        "rp2350 decode cache all-miss at {:.1}% of all-hit (>= {:.0}% expected). \
         Check the miss path of cpu::decode_cache.",
        ratio * 100.0,
        min_ratio * 100.0
    );
    perf_gate!(
        ratio_only() || miss >= floor,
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

/// Skipping all-idle intervals gives over 20,000x in release. Ordinary
/// dual-core batching alone gives about 5x and must fail the 100x gate.
#[test]
fn batch_gain_dualcore_idle() {
    let _serial = serialize_perf_test();
    let Some(elf) = DUALCORE_IDLE_ELF.as_ref() else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let steps = 1_000_000;
    let per_tick = measure_elf_sps(elf, steps, false);
    let batched = measure_elf_sps(elf, steps, true);
    let gain = batched / per_tick;
    let min_gain = 100.0;
    println!(
        "rp2350 batch_gain_dualcore_idle: run_until {batched:.3e} / step_one {per_tick:.3e} \
         = {gain:.2}x, threshold >= {min_gain:.2}x (asserted in release only)"
    );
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
        mimop_testkit::toolchain::require_toolchain_or_skip(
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
    mimop_rp2350::sysctrl::write(
        &mut sys.periph,
        0x4003_8004 + 25 * 4,
        0x56,
        mimop_rp_common::write_kind::WriteKind::Normal,
        0,
    );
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
