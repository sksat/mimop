//! Run after tests/firmware/check.sh. Measure only the active startup interval.
use mimop_ch32x035::System;
use std::time::Instant;

fn main() {
    let elf = std::fs::read("target/riscv32imc-unknown-none-elf/debug/blinky").unwrap();
    let s = System::load(&elf).unwrap();
    let start = Instant::now();
    for _ in 0..50 {
        let mut run = s.clone();
        for _ in 0..100_000 {
            assert!(!run.hart.sleeping());
            run.step_one().unwrap();
        }
        std::hint::black_box(run);
    }
    println!("{:.0} active steps/s", 5e6 / start.elapsed().as_secs_f64());
}
