use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_rp_pico::PicoSystem;
use essiun_scenario::rust_api::{gpio, ticks};
use essiun_scenario::{RunConfig, run};

fn pico() -> PicoSystem {
    let mut board = PicoSystem::new();
    let pc = 0x2000_0000u32;
    let code = [
        0x4804u16, 0x2104, 0x6842, 0x420a, 0xd0fc, 0x4903, 0x6241, 0x6141, 0xe7f8, 0x46c0,
    ];
    for (i, word) in code.iter().enumerate() {
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc + (i as u32) * 2, &word.to_le_bytes());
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
#[test]
fn pico_mirrors_input_and_is_deterministic() {
    let run_once = || {
        let mut board = pico();
        run(
            &mut board,
            RunConfig {
                seed: 42,
                limit_ticks: 1000,
            },
            |s| async move {
                s.gpio_named("GP2")?.set(true)?;
                let event = s.wait(gpio(25).rise()).within(ticks(100)).await?;
                assert_eq!(event.tick, 8);
                s.log(format!("rise at {}", event.tick));
                Ok(())
            },
        )
    };
    let first = run_once();
    assert!(first.passed, "{first}");
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&run_once()).unwrap()
    );
}
fn uno() -> ArduinoUnoSystem {
    let mut board = ArduinoUnoSystem::new();
    let code = [0xe200u16, 0xb904, 0xb119, 0xff12, 0xcffe, 0xb905, 0xcffc];
    for (i, word) in code.iter().enumerate() {
        board.soc_mut().load_flash(i * 2, &word.to_le_bytes());
    }
    board
}
#[test]
fn uno_mirrors_d2_to_d13() {
    let mut board = uno();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: 1000,
        },
        |s| async move {
            s.gpio_named("D2")?.set(true)?;
            let event = s.wait(gpio(5).rise()).within(ticks(100)).await?;
            assert!(event.tick > 0);
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
}
#[test]
fn spawned_task_keeps_the_run_alive() {
    let mut board = pico();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: 100,
        },
        |s| async move {
            let child = s.clone();
            s.spawn(async move {
                child.sleep(ticks(20)).await?;
                child.log("child done");
                Ok(())
            });
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
    assert!(outcome.end_tick >= 20);
    assert_eq!(outcome.log.last().unwrap().1, "child done");
}
#[test]
fn spawned_rejection_fails_fast() {
    use essiun_scenario::report::{Failure, FailureKind};
    let mut board = pico();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: 100,
        },
        |s| async move {
            let child = s.clone();
            s.spawn(async move {
                child.sleep(ticks(20)).await?;
                Err(Failure::new(
                    FailureKind::ScriptError,
                    child.now(),
                    "child failed",
                ))
            });
            Ok(())
        },
    );
    assert_eq!(outcome.failure.unwrap().kind, FailureKind::ScriptError);
}
#[test]
fn stalled_and_run_limit_are_distinct() {
    use essiun_scenario::report::FailureKind;
    let mut board = pico();
    let stalled = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: 100,
        },
        |_| async move {
            std::future::pending::<()>().await;
            Ok(())
        },
    );
    assert_eq!(stalled.failure.unwrap().kind, FailureKind::Stalled);
    let mut board = pico();
    let limited = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: 10,
        },
        |s| async move {
            s.sleep(ticks(100)).await?;
            Ok(())
        },
    );
    assert_eq!(limited.failure.unwrap().kind, FailureKind::RunLimit);
}
/// A boundary that only matters for time (a sleep target) must not re-deliver
/// the events of the last observed boundary.
#[test]
fn time_only_boundaries_do_not_replay_earlier_events() {
    let mut board = pico();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: 1000,
        },
        |s| async move {
            let rises = s.count(gpio(25).rise());
            s.gpio_named("GP2")?.set(true)?;
            s.wait(gpio(25).rise()).within(ticks(100)).await?;
            s.sleep(ticks(10)).await?;
            s.sleep(ticks(10)).await?;
            rises.expect(1)?;
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
}
