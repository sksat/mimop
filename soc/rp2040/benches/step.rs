use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use essiun_core::time::{Tick, TickDelta};
use essiun_rp2040::system::Rp2040System;
use essiun_testkit::firmware;

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

fn load_elf(name: &str) -> Vec<u8> {
    firmware::build_asm(MANIFEST_DIR, name).unwrap_or_else(|| {
        panic!("failed to build {name}.elf — is arm-none-eabi toolchain installed?")
    })
}

fn create_system(elf: &[u8]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("failed to load ELF");
    sys
}

fn bench_step_one(c: &mut Criterion) {
    let blink_elf = load_elf("blink_simple");
    let store42_elf = load_elf("store42");

    let mut group = c.benchmark_group("step_one");

    group.bench_function("blink_simple", |b| {
        let mut sys = create_system(&blink_elf);
        b.iter(|| {
            black_box(sys.step_one());
        });
    });

    group.bench_function("store42", |b| {
        // store42 halts quickly, so reset before each iteration batch
        b.iter_custom(|iters| {
            let start = std::time::Instant::now();
            for _ in 0..iters {
                let mut sys = create_system(&store42_elf);
                for _ in 0..10 {
                    black_box(sys.step_one());
                }
            }
            start.elapsed()
        });
    });

    group.finish();
}

fn bench_run_until(c: &mut Criterion) {
    let blink_elf = load_elf("blink_simple");

    let mut group = c.benchmark_group("run_until");

    // Benchmark running 10,000 steps of blink_simple
    group.bench_function("blink_simple_10k", |b| {
        b.iter_custom(|iters| {
            let start = std::time::Instant::now();
            for _ in 0..iters {
                let mut sys = create_system(&blink_elf);
                sys.run_until(Tick::ZERO + TickDelta(10_000));
                black_box(&sys);
            }
            start.elapsed()
        });
    });

    // Benchmark running 100,000 steps
    group.bench_function("blink_simple_100k", |b| {
        b.iter_custom(|iters| {
            let start = std::time::Instant::now();
            for _ in 0..iters {
                let mut sys = create_system(&blink_elf);
                sys.run_until(Tick::ZERO + TickDelta(100_000));
                black_box(&sys);
            }
            start.elapsed()
        });
    });

    group.finish();
}

criterion_group!(benches, bench_step_one, bench_run_until);
criterion_main!(benches);
