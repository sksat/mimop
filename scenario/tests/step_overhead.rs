use essiun_core::board::BoardSystem;
use essiun_rp_pico::PicoSystem;
use essiun_scenario::rust_api::{gpio, ms};
use essiun_scenario::{RunConfig, run};
use std::time::Instant;
fn pico() -> PicoSystem {
    let mut board = PicoSystem::new();
    let pc = 0x2000_0000u32;
    let code = [
        0x4804u16, 0x2104, 0x6842, 0x420a, 0xd0fc, 0x4903, 0x6241, 0x6141, 0xe7f8, 0x46c0,
    ];
    for (i, w) in code.iter().enumerate() {
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc + (i as u32) * 2, &w.to_le_bytes());
    }
    board
        .soc_mut()
        .bus
        .sram_mut()
        .load(pc + 20, &0xd000_0000u32.to_le_bytes());
    board
        .soc_mut()
        .bus
        .sram_mut()
        .load(pc + 24, &(1u32 << 25).to_le_bytes());
    board.soc_mut().core0.cpu.pc = pc;
    board
}
/// Wall-clock comparison of a quiet scenario boundary against a raw
/// `step_one` loop and a bare `Session::step` loop (100 ms of virtual time).
/// Run in release: `cargo test --release -p essiun-scenario --test
/// step_overhead -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_step_overhead() {
    let n = 12_500_000u64;
    let mut b = pico();
    let t = Instant::now();
    while b.current_tick().0 < n {
        BoardSystem::step_one(&mut b);
    }
    let raw = t.elapsed();
    let mut b = pico();
    let t = Instant::now();
    let o = run(
        &mut b,
        RunConfig {
            seed: 0,
            limit_ticks: n * 2,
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
    let mut session = essiun_wave::session::Session::new(Default::default());
    let t = Instant::now();
    while b.current_tick().0 < n {
        session.step(&mut b).unwrap();
        std::hint::black_box(essiun_core::board_io::BoardSignals::gpio_pad_levels(&b));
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
