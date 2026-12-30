mod common;
use common::{pico, uno};
use mimop::scenario::report::FailureKind;
use mimop::scenario::rust_api::{gpio, ticks};
use mimop::scenario::{RunConfig, run};

#[test]
fn pico_mirrors_input_and_is_deterministic() {
    let run_once = || {
        let mut board = pico();
        run(
            &mut board,
            RunConfig {
                seed: 42,
                limit_ticks: Some(1000),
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

#[test]
fn rust_wait_validates_soc_pin_range() {
    let mut board = mimop_pico2::Pico2::new();
    let observed = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
        },
        |s| async move {
            s.wait(gpio(40).level(false)).await?;
            assert_eq!(s.gpio(40).err().unwrap().kind, FailureKind::ScriptError);
            Ok(())
        },
    );
    assert!(observed.passed, "{observed}");

    let mut board = mimop_pico2::Pico2::new();
    let invalid = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
        },
        |s| async move { s.wait(gpio(48).rise()).await.map(|_| ()) },
    );
    assert_eq!(
        invalid.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError
    );
    assert!(invalid.failure.as_ref().unwrap().message.contains("pin 48"));

    let mut board = mimop_pico2::Pico2::new();
    let counter = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
        },
        |s| async move {
            s.count(gpio(48).rise());
            Ok(())
        },
    );
    assert_eq!(
        counter.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError
    );

    let mut board = mimop_pico2::Pico2::new();
    let monitor = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
        },
        |s| async move {
            s.monitor().always(gpio(48).is_low());
            Ok(())
        },
    );
    assert_eq!(
        monitor.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError
    );
}
#[test]
fn uno_mirrors_d2_to_d13() {
    let mut board = uno();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(1000),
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
            limit_ticks: Some(100),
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
    use mimop::scenario::report::{Failure, FailureKind};
    let mut board = pico();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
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
    use mimop::scenario::report::FailureKind;
    let mut board = pico();
    let stalled = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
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
            limit_ticks: Some(10),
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
            limit_ticks: Some(1000),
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

#[test]
fn pico_releases_button_to_firmware_pull_up() {
    let mut board = pico();
    // STR r0,[r1] enables GPIO2 IE and PUE, then B .
    let soc = board.soc_mut();
    soc.bus.sram_mut().load(0x2000_0000, &[8, 0x60, 0xfe, 0xe7]);
    soc.core0.cpu.r[0] = 0x48;
    soc.core0.cpu.r[1] = 0x4001_c00c;
    let result = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
        },
        |s| async move {
            let button = s.gpio_named("GP2")?;
            s.wait(gpio(2).level(true)).await?;
            button.set(false)?;
            s.wait(gpio(2).level(false)).await?;
            button.release()?;
            s.wait(gpio(2).level(true)).await?;
            Ok(())
        },
    );
    assert!(result.passed, "{result}");
}

use mimop::scenario::Runner;
#[test]
fn interrupted_run() {
    let mut board = pico();
    let mut runner = Runner::new(&mut board, RunConfig::default());
    runner
        .session_mut()
        .set_interrupt(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            true,
        )));
    let failure = runner
        .run(|s| async move {
            s.sleep(ticks(100)).await?;
            Ok(())
        })
        .failure
        .unwrap();
    assert_eq!(failure.kind, FailureKind::RunLimit);
    assert_eq!(failure.message, "interrupted");
    assert_eq!(failure.tick, 0);
    runner.finish().unwrap();
}
#[test]
fn quiet_skip_matches_forced_observation() {
    let execute = |observe_until: Option<u64>| {
        let mut board = pico();
        let mut runner = Runner::new(
            &mut board,
            RunConfig {
                seed: 1,
                limit_ticks: Some(1000),
            },
        );

        runner.run(move |s| async move {
            // A one-tick sleep forces observation at every instruction boundary.
            if let Some(end) = observe_until {
                let clock = s.clone();
                s.spawn(async move {
                    while clock.now() < end {
                        clock.sleep(ticks(1)).await?;
                    }
                    Ok(())
                });
            }
            let rises = s.count(gpio(25).rise());
            s.monitor()
                .implies(gpio(25).rise(), gpio(25).fall(), ticks(20));
            s.gpio(2)?.set(true)?;
            s.wait(gpio(25).rise()).within(ticks(100)).await?;
            s.wait(gpio(25).level(true)).await?;
            s.sleep(ticks(10)).await?;
            rises.expect(1)?;
            Ok(())
        })
    };
    let skipped = execute(None);
    let forced = execute(Some(skipped.end_tick));
    assert_eq!(skipped.passed, forced.passed);
    assert_eq!(skipped.failure, forced.failure);
    assert_eq!(skipped.end_tick, forced.end_tick);
    assert_eq!(skipped.log, forced.log);
    assert_eq!(skipped.inputs, forced.inputs);
}
