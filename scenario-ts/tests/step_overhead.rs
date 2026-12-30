use mimop_core::board::Board;
#[path = "../../scenario/tests/common/mod.rs"]
mod common;
use common::pico;
use mimop_scenario::rust_api::{gpio, ms};
use mimop_scenario::{RunConfig, run};
use std::time::Instant;
/// Wall-clock comparison of a quiet scenario boundary against a raw
/// `step_one` loop and a bare `Session::step` loop (100 ms of virtual time).
/// Run in release: `cargo test --release -p mimop-scenario --test
/// step_overhead -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_step_overhead() {
    let n = 12_500_000u64;
    let mut b = pico();
    let t = Instant::now();
    while b.current_tick().0 < n {
        Board::step_one(&mut b);
    }
    let raw = t.elapsed();
    let mut b = pico();
    let t = Instant::now();
    let o = run(
        &mut b,
        RunConfig {
            seed: 0,
            limit_ticks: Some(n * 2),
        },
        |s| async move {
            let _c = s.count(gpio(25).rise());
            s.sleep(ms(100)).await?;
            Ok(())
        },
    );
    let sc = t.elapsed();
    assert!(o.passed, "{o}");
    let mut b = pico();
    let mut session = mimop_record::session::Session::new(Default::default());
    let t = Instant::now();
    while b.current_tick().0 < n {
        session.step(&mut b).unwrap();
        std::hint::black_box(mimop_core::board_io::BoardSignals::gpio_pad_levels(&b));
    }
    eprintln!("session.step + pad sample: {:?}", t.elapsed());
    eprintln!(
        "raw step_one: {:?} ({:.1} Mstep/s); scenario: {:?} ({:.2}x)",
        raw,
        n as f64 / raw.as_secs_f64() / 1e6,
        sc,
        sc.as_secs_f64() / raw.as_secs_f64()
    );
}

#[test]
#[ignore]
fn bench_ts_step_overhead() {
    let n = 12_500_000u64;
    let mut b = pico();
    let t = Instant::now();
    let o = mimop_scenario_ts::ts::run_ts(
        &mut b,
        RunConfig { seed: 0, limit_ticks: Some(n * 2) },
        "export default async function(s) { const c = s.count(s.gpio(25).rise()); await s.sleep('100ms'); }",
        "bench.ts",
    ).unwrap();
    assert!(o.passed, "{o}");
    eprintln!(
        "TS scenario: {:?} ({:.1} Mstep/s)",
        t.elapsed(),
        n as f64 / t.elapsed().as_secs_f64() / 1e6
    );
}
