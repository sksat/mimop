use criterion::{Criterion, black_box, criterion_group, criterion_main};
use essiun_core::time::{Tick, TickDelta};
use essiun_rp2040::system::Rp2040System;

/// Pre-built blink_simple.elf (assembly firmware: tight delay loop with GPIO toggle).
const BLINK_SIMPLE_ELF: &[u8] = include_bytes!("../tests/firmware/blink_simple.elf");

/// Pre-built store42.elf (minimal firmware: stores 42 to memory and halts).
const STORE42_ELF: &[u8] = include_bytes!("../tests/firmware/store42.elf");

fn create_system(elf: &[u8]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("failed to load ELF");
    sys
}

fn bench_step_one(c: &mut Criterion) {
    let mut group = c.benchmark_group("step_one");

    group.bench_function("blink_simple", |b| {
        let mut sys = create_system(BLINK_SIMPLE_ELF);
        b.iter(|| {
            black_box(sys.step_one());
        });
    });

    group.bench_function("store42", |b| {
        // store42 halts quickly, so reset before each iteration batch
        b.iter_custom(|iters| {
            let start = std::time::Instant::now();
            for _ in 0..iters {
                let mut sys = create_system(STORE42_ELF);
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
    let mut group = c.benchmark_group("run_until");

    // Benchmark running 10,000 steps of blink_simple
    group.bench_function("blink_simple_10k", |b| {
        b.iter_custom(|iters| {
            let start = std::time::Instant::now();
            for _ in 0..iters {
                let mut sys = create_system(BLINK_SIMPLE_ELF);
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
                let mut sys = create_system(BLINK_SIMPLE_ELF);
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
