#![cfg(feature = "ts")]
mod common;
use common::{pico, uno};
use essiun_scenario::RunConfig;
use essiun_scenario::report::FailureKind;
use essiun_scenario::rust_api::{gpio, ticks};
use essiun_scenario::ts::run_ts;

fn run(source: &str) -> essiun_scenario::report::ScenarioOutcome {
    run_ts(
        &mut pico(),
        RunConfig {
            seed: 42,
            limit_ticks: Some(1000),
        },
        source,
        "test.ts",
    )
    .unwrap()
}
#[test]
fn duration_helpers_format_and_reject_invalid_numbers() {
    let outcome = run(r#"export default async function(s) {
      s.log(s.ms(2), s.us(0.5), s.ns(3), s.sec(1.25));
      for (const value of [-1, NaN, Infinity, -Infinity]) {
        for (const helper of [s.ms, s.us, s.ns, s.sec]) {
          try { helper(value); throw new Error('accepted invalid duration'); }
          catch (error) { if (!(error instanceof RangeError)) throw error; }
        }
      }
    }"#);
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.log[0].1, "2ms 0.5us 3ns 1.25s");
}
#[test]
fn runaway_budget_is_per_quiescence() {
    let runaway = run("export default async function(s) { while (true) {} }");
    let failure = runaway.failure.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::ScriptError, "{runaway}");
    assert!(
        failure
            .message
            .contains("did not yield within the runaway budget")
    );

    let mut board = pico();
    let yielding = run_ts(
        &mut board,
        RunConfig { seed: 0, limit_ticks: Some(300_000) },
        "export default async function(s) { for (let i=0; i<300; i++) { let sum=0; for (let j=0; j<5000; j++) sum+=j; await s.sleep('1us'); } }",
        "yielding.ts",
    ).unwrap();
    assert!(yielding.passed, "{yielding}");
}

#[test]
fn observing_pin_outside_drive_mask_is_allowed() {
    let mut board = essiun_rp_pico2::Pico2System::new();
    let outcome = run_ts(
        &mut board,
        RunConfig { seed: 0, limit_ticks: Some(100) },
        "export default async function(s) { await s.wait(s.gpio(40).low()); try { s.gpio(40).set(true); } catch(e) { s.log(e.message); } }",
        "pico2.ts",
    ).unwrap();
    assert!(outcome.passed, "{outcome}");
    assert!(outcome.log[0].1.contains("unsupported GPIO pin 40"));
}
#[test]
fn gpio_wait_and_repeat_are_deterministic() {
    let source = "export default async function(s) { s.gpio('GP2').set(true); const e = await s.wait(s.gpio(25).rise(), {within:'1ms'}); s.log(e.tick); }";
    let first = run(source);
    assert!(first.passed, "{first}");
    assert_eq!(first.log[0].1, "8");
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&run(source)).unwrap()
    );
}
#[test]
fn deadline_rejection_is_catchable_and_uncaught_keeps_kind() {
    let caught = run(
        "export default async function(s) { try { await s.wait(s.gpio(25).rise(),{within:'1ns'}); } catch(e) { s.log(e.kind); } }",
    );
    assert!(caught.passed, "{caught}");
    assert_eq!(caught.log[0].1, "WaitTimeout");
    let failed =
        run("export default async function(s) { await s.wait(s.gpio(25).rise(),{within:'1ns'}); }");
    assert_eq!(
        failed.failure.as_ref().unwrap().kind,
        FailureKind::WaitTimeout
    );
    assert_eq!(
        failed.failure.as_ref().unwrap().site.as_ref().unwrap().file,
        "test.ts"
    );
    assert!(
        (42..=85).contains(
            &failed
                .failure
                .as_ref()
                .unwrap()
                .site
                .as_ref()
                .unwrap()
                .column
        )
    );
}
#[test]
fn deterministic_environment_and_rng() {
    let o = run(
        "export default async function(s) { s.log(typeof Date,typeof setTimeout,typeof performance,typeof WeakRef,typeof FinalizationRegistry); try { Math.random(); } catch(e) { s.log(e.message); } s.log(s.rng('bounce').nextU64()); }",
    );
    assert!(o.passed, "{o}");
    assert_eq!(
        o.log[0].1,
        "undefined undefined undefined undefined undefined"
    );
    assert!(o.log[1].1.contains("disabled"));
    assert_eq!(o.log[2].1, "17943526707046344753");
}
#[test]
fn promise_all_and_spawned_task() {
    let source = "export default async function(s) { s.gpio(2).set(true); s.spawn(async () => { await s.sleep('80ns'); s.log('spawn'); }); await Promise.all([s.wait(s.gpio(25).rise(),{within:'1ms'}),s.sleep('80ns')]); s.log('main'); }";
    let o = run(source);
    assert!(o.passed, "{o}");
    assert!(o.log.iter().any(|(_, text)| text == "spawn"));
    assert!(o.log.iter().any(|(_, text)| text == "main"));
}
#[test]
fn first_spawn_rejection_wins() {
    let outcome = run(
        "export default async function(s) { s.spawn(async () => { throw new Error('first'); }); s.spawn(async () => { throw new Error('second'); }); }",
    );
    assert!(
        outcome.failure.as_ref().unwrap().message.contains("first"),
        "{outcome}"
    );
}
#[test]
fn monitor_violation_stops_both_drivers_before_resumption() {
    let source = "export default async function(s) { s.monitor.never(s.gpio(25).rise()); s.spawn(async () => { await s.wait(s.gpio(25).rise()); s.gpio(2).set(false); s.log('resumed after violation'); }); s.gpio(2).set(true); await s.sleep('10us'); }";
    let js = run(source);
    let rust = essiun_scenario::run(
        &mut pico(),
        RunConfig {
            seed: 42,
            limit_ticks: Some(1000),
        },
        |s| async move {
            s.monitor().never(gpio(25).rise());
            let child = s.clone();
            s.spawn(async move {
                child.wait(gpio(25).rise()).await?;
                child.gpio(2)?.set(false)?;
                child.log("resumed after violation");
                Ok(())
            });
            s.gpio(2)?.set(true)?;
            s.sleep(ticks(1250)).await?;
            Ok(())
        },
    );
    let jf = js.failure.as_ref().unwrap();
    let rf = rust.failure.as_ref().unwrap();
    assert_eq!(jf.kind, FailureKind::MonitorViolation);
    assert_eq!(jf.kind, rf.kind);
    assert_eq!(jf.tick, rf.tick);
    assert_eq!(js.log, rust.log);
    assert_eq!(js.inputs, rust.inputs);
    assert_eq!(js.inputs.len(), 1);
    assert!(
        !js.log
            .iter()
            .any(|(_, text)| text.contains("resumed after violation"))
    );
    assert!(!jf.recent_gpio.is_empty());
}
#[test]
fn monitor_violation_has_site() {
    let source = "export default async function(s) {\n  s.monitor.implies(s.gpio(25).rise(),s.gpio(24).rise(),'1ns');\n  s.gpio(2).set(true);\n  await s.sleep('1us');\n}";
    let o = run(source);
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::MonitorViolation,
        "{o}"
    );
    assert_eq!(o.failure.as_ref().unwrap().site.as_ref().unwrap().line, 2);
    assert_eq!(
        o.failure.as_ref().unwrap().condition.as_deref(),
        Some("rise(gpio25) -> rise(gpio24) within 8ns")
    );
}
#[test]
fn unhandled_rejection_is_script_error() {
    let o = run(
        "export default async function(s) { Promise.reject(new Error('orphan')); await s.sleep('1ns'); }",
    );
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError,
        "{o}"
    );
    assert!(o.failure.as_ref().unwrap().message.contains("orphan"));
}
#[test]
fn spawn_outlives_main_and_count_mismatch_can_be_caught() {
    let o = run(
        "export default async function(s) { const c=s.count(s.gpio(25).rise()); try { c.expect(1); } catch(e) { s.log(e.kind); } s.spawn(async () => { await s.sleep('100ns'); s.log('child'); }); }",
    );
    assert!(o.passed, "{o}");
    assert_eq!(o.log[0].1, "CountMismatch");
    assert_eq!(o.log[1].1, "child");
    assert!(o.end_tick > 0);
}
#[test]
fn fabricated_from_event_is_rejected() {
    let o = run(
        "export default async function(s) { await s.wait(s.gpio(25).rise(), {from:{tick:0n}}); }",
    );
    assert_eq!(o.failure.as_ref().unwrap().kind, FailureKind::ScriptError);
}
#[test]
fn evaluated_module_import_has_no_loader() {
    let o = run(
        "export default async function(s) { try { await eval(\"import('x')\"); } catch(e) { s.log('blocked'); } }",
    );
    assert!(o.passed, "{o}");
    assert_eq!(o.log[0].1, "blocked");
}
#[test]
fn uno_named_pins_drive_mirror() {
    let mut board = uno();
    let o=run_ts(&mut board,RunConfig { seed:0,limit_ticks:Some(1000) },"export default async function(s) { s.gpio('D2').set(true); await s.wait(s.gpio('D13').rise(),{within:'1ms'}); }","uno.ts").unwrap();
    assert!(o.passed, "{o}");
}
#[test]
fn uno_rejects_rp_aliases_at_runtime() {
    let mut board = uno();
    let outcome = run_ts(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
        },
        "export default async function(s) { s.gpio('GP13').set(true); }",
        "uno.ts",
    )
    .unwrap();
    let failure = outcome.failure.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::ScriptError);
    assert!(failure.message.contains("unknown pin GP13"), "{outcome}");
}
#[test]
fn count_mismatch_uses_registration_site() {
    let o = run(
        "export default async function(s) {\n const c=s.count(s.gpio(25).rise());\n c.expect(1);\n}",
    );
    let failure = o.failure.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::CountMismatch, "{o}");
    assert_eq!(failure.site.as_ref().unwrap().line, 2);
}
#[test]
fn rejected_uart_input_retains_request_site() {
    let o =
        run("export default async function(s) {\n s.uart(0).send('x');\n await s.sleep('1ns');\n}");
    let failure = o.failure.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::InputRejected, "{o}");
    assert_eq!(failure.site.as_ref().unwrap().line, 2);
}
#[test]
fn regex_flags_are_checked_at_registration() {
    let o = run("export default async function(s) { await s.wait(s.uart(0).line(/x/g)); }");
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError,
        "{o}"
    );
    assert!(o.failure.as_ref().unwrap().message.contains("regex flag"));
}
#[test]
fn event_from_bound_is_accepted() {
    let o = run(
        "export default async function(s) { s.gpio(2).set(true); const e=await s.wait(s.gpio(25).rise(),{within:'1ms'}); const level=await s.wait(s.gpio(25).high(),{from:e,within:'0ns'}); s.log(level.tick); }",
    );
    assert!(o.passed, "{o}");
    assert_eq!(o.log[0].1, "8");
}
#[test]
fn state_combinators_run_in_engine() {
    let o = run(
        "export default async function(s) { s.monitor.always(s.all(s.gpio(2).isLow(),s.not(s.gpio(25).isHigh()))); s.gpio(2).set(true); await s.sleep('1us'); }",
    );
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::MonitorViolation,
        "{o}"
    );
}
#[test]
fn spawned_rejection_fails_run() {
    let o = run(
        "export default async function(s) { s.spawn(async () => { await s.sleep('1ns'); throw new Error('child failed'); }); }",
    );
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError,
        "{o}"
    );
    assert!(o.failure.as_ref().unwrap().message.contains("child failed"));
}
