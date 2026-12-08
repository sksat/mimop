mod common;

use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_scenario::RunConfig;
use essiun_scenario::report::{FailureKind, ScenarioOutcome};
use essiun_scenario::runner::{Progress, Runner, ScenarioRun};
use essiun_scenario::rust_api::{gpio, ticks};
use essiun_wave::session::{Session, SessionOptions, SessionReport};
use proptest::prelude::*;

fn config(limit: u64) -> RunConfig {
    RunConfig {
        seed: 7,
        limit_ticks: Some(limit),
    }
}
fn session<'a>() -> Session<'a> {
    Session::new(SessionOptions { step_mode: true })
}
fn result(outcome: ScenarioOutcome, report: SessionReport) -> (serde_json::Value, String) {
    (
        serde_json::to_value(outcome).unwrap(),
        format!(
            "{:?} {:?} {:?} {:?}",
            report.applied, report.uart_tx, report.warnings, report.remaining
        ),
    )
}
fn drive<B, R>(board: &mut B, mut run: R, budgets: &[u64]) -> (ScenarioOutcome, R)
where
    B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized,
    R: Resumable,
{
    let mut index = 0;
    loop {
        let budget = budgets[index % budgets.len()];
        index += 1;
        match run.resume(board, budget) {
            Progress::Running => assert!(index < 2000, "run did not finish"),
            Progress::Done(outcome) => return (outcome, run),
        }
    }
}
trait Resumable {
    fn resume<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        budget: u64,
    ) -> Progress;
}
impl Resumable for ScenarioRun<'_> {
    fn resume<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        budget: u64,
    ) -> Progress {
        ScenarioRun::resume(self, board, budget)
    }
}
#[cfg(feature = "ts")]
impl Resumable for essiun_scenario::ts::TsRun<'_> {
    fn resume<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        budget: u64,
    ) -> Progress {
        essiun_scenario::ts::TsRun::resume(self, board, budget)
    }
}
#[derive(Clone, Copy, Debug)]
enum Case {
    Pass,
    Timeout,
    Monitor,
    Limit,
    LimitZero,
    Stalled,
    ScriptError,
    Uart,
    Spawn,
}
fn rust_case<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized>(
    board: &mut B,
    case: Case,
    budgets: &[u64],
) -> (serde_json::Value, String) {
    let limit = if matches!(case, Case::LimitZero) {
        0
    } else {
        100
    };
    let run = ScenarioRun::start(
        board,
        session(),
        config(limit),
        move |s| async move {
            match case {
                Case::Pass => {
                    s.gpio(2)?.set(true)?;
                    let event = s.wait(gpio(25).rise()).within(ticks(8)).await?;
                    assert_eq!(event.tick, 8);
                    s.sleep(ticks(9)).await?;
                }
                Case::Timeout => {
                    s.wait(gpio(25).rise()).within(ticks(2)).await?;
                }
                Case::Monitor => {
                    s.monitor().never(gpio(25).rise());
                    s.gpio(2)?.set(true)?;
                    s.sleep(ticks(30)).await?;
                }
                Case::Limit | Case::LimitZero => {
                    s.sleep(ticks(200)).await?;
                }
                Case::Stalled => {
                    std::future::pending::<()>().await;
                }
                Case::ScriptError => {
                    return Err(essiun_scenario::report::Failure::new(
                        FailureKind::ScriptError,
                        s.now(),
                        "script error",
                    ));
                }
                Case::Uart => {
                    s.uart(0)?.send(vec![b'x'; 40], Some(9600))?;
                    s.sleep(ticks(30)).await?;
                }
                Case::Spawn => {
                    let child = s.clone();
                    s.spawn(async move {
                        child.sleep(ticks(17)).await?;
                        child.log("spawn");
                        Ok(())
                    });
                    s.sleep(ticks(9)).await?;
                }
            }
            Ok(())
        },
        |_, _| Ok(()),
    );
    let (outcome, run) = drive(board, run, budgets);
    result(outcome, run.finish(board).unwrap())
}
#[test]
fn rust_cases_match_across_budgets() {
    for case in [
        Case::Pass,
        Case::Timeout,
        Case::Monitor,
        Case::Limit,
        Case::LimitZero,
        Case::Stalled,
        Case::ScriptError,
        Case::Uart,
        Case::Spawn,
    ] {
        let expected = rust_case(&mut common::pico(), case, &[u64::MAX]);
        let failure = &expected.0["failure"];
        match case {
            Case::Pass | Case::Spawn => assert_eq!(expected.0["passed"], true),
            Case::Timeout => {
                assert_eq!(failure["kind"], "WaitTimeout");
                assert_eq!(failure["deadline"], 2);
                assert_eq!(failure["tick"], 3);
            }
            Case::Monitor => assert_eq!(failure["kind"], "MonitorViolation"),
            Case::Limit | Case::LimitZero => assert_eq!(failure["kind"], "RunLimit"),
            Case::Stalled => assert_eq!(failure["kind"], "Stalled"),
            Case::ScriptError => assert_eq!(failure["kind"], "ScriptError"),
            Case::Uart => assert_eq!(failure["kind"], "InputRejected"),
        }
        for budgets in [&[0, 1][..], &[1][..], &[2][..], &[7][..], &[1000][..]] {
            assert_eq!(
                rust_case(&mut common::pico(), case, budgets),
                expected,
                "{case:?} {budgets:?}"
            );
        }
    }
    let expected = rust_case(&mut common::uno(), Case::Limit, &[u64::MAX]);
    assert_eq!(rust_case(&mut common::uno(), Case::Limit, &[1]), expected);
}

#[test]
fn existing_rust_runner_uses_identical_result_path() {
    let mut board = common::pico();
    let mut runner = Runner::with_session(&mut board, session(), config(100));
    let outcome = runner.run(|s| async move {
        s.gpio(2)?.set(true)?;
        let event = s.wait(gpio(25).rise()).within(ticks(8)).await?;
        assert_eq!(event.tick, 8);
        s.sleep(ticks(9)).await?;
        Ok(())
    });
    let report = runner.finish().unwrap();
    assert_eq!(
        result(outcome, report),
        rust_case(&mut common::pico(), Case::Pass, &[1])
    );
}
#[test]
fn dropping_run_leaves_board_usable() {
    let mut board = common::pico();
    let mut run = ScenarioRun::start_rust(
        &mut board,
        session(),
        config(100),
        |s| async move {
            s.sleep(ticks(50)).await?;
            Ok(())
        },
        |_, _| Ok(()),
    );
    assert!(matches!(run.resume(&mut board, 2), Progress::Running));
    drop(run);
    assert!(board.step_one().is_some());
}

#[test]
fn terminal_state_precedes_zero_budget_and_done_is_stable() {
    let mut board = common::pico();
    let mut run = ScenarioRun::start_rust(
        &mut board,
        session(),
        config(0),
        |s| async move { s.sleep(ticks(10)).await.map(|_| ()) },
        |_, _| Ok(()),
    );
    let first = match run.resume(&mut board, 0) {
        Progress::Done(outcome) => outcome,
        Progress::Running => panic!("limit zero must finish at the initial boundary"),
    };
    assert_eq!(first.failure.as_ref().unwrap().kind, FailureKind::RunLimit);
    let second = match run.resume(&mut board, 0) {
        Progress::Done(outcome) => outcome,
        Progress::Running => panic!("completed run resumed as running"),
    };
    assert_eq!(first, second);
}

#[test]
fn uart_tx_stream_grows_across_slices() {
    let mut board = common::pico();
    let mut run = ScenarioRun::start_rust(
        &mut board,
        session(),
        config(100),
        |s| async move {
            s.sleep(ticks(20)).await?;
            Ok(())
        },
        |_, _| Ok(()),
    );
    let mut seen = Vec::new();
    for byte in b"ABC" {
        board.soc_mut().periph.uart0.write(0, u32::from(*byte));
        assert!(matches!(run.resume(&mut board, 1), Progress::Running));
        let current = run.session().uart_tx(0).to_vec();
        assert!(current.starts_with(&seen));
        seen = current;
    }
    assert_eq!(seen, b"ABC");
    let (outcome, run) = drive(&mut board, run, &[1]);
    assert!(outcome.passed);
    assert_eq!(run.finish(&mut board).unwrap().uart_tx[0], seen);
}

fn continuation_case(budgets: &[u64]) -> (serde_json::Value, String) {
    let mut board = common::pico();
    board.soc_mut().periph.uart0.write(0x030, 1 | (1 << 9));
    let run = ScenarioRun::start_rust(
        &mut board,
        session(),
        config(100),
        |s| async move {
            s.uart(0)?.send(vec![b'x'; 513], Some(125_000_000))?;
            s.sleep(ticks(30)).await?;
            Ok(())
        },
        |_, _| Ok(()),
    );
    let (outcome, run) = drive(&mut board, run, budgets);
    assert!(!outcome.inputs[0].continuations.is_empty());
    result(outcome, run.finish(&mut board).unwrap())
}

#[test]
fn real_pico_uart_continuation_matches_slices() {
    let expected = continuation_case(&[u64::MAX]);
    for budgets in [&[0, 1][..], &[1][..], &[2][..], &[7][..], &[1000][..]] {
        assert_eq!(continuation_case(budgets), expected);
    }
}

#[cfg(feature = "ts")]
fn ts_continuation_case(budgets: &[u64]) -> (serde_json::Value, String) {
    let mut board = common::pico();
    board.soc_mut().periph.uart0.write(0x030, 1 | (1 << 9));
    let source = "export default async function(s) { s.uart(0).send('x'.repeat(513), {baud:125000000}); await s.sleep('240ns'); }";
    let compiled = essiun_scenario::ts::compile(source, "continuation.ts").unwrap();
    let run =
        essiun_scenario::ts::TsRun::start(&mut board, session(), config(100), compiled, |_, _| {
            Ok(())
        });
    let (outcome, run) = drive(&mut board, run, budgets);
    assert!(!outcome.inputs[0].continuations.is_empty());
    result(outcome, run.finish(&mut board).unwrap())
}

#[cfg(feature = "ts")]
#[test]
fn ts_uart_continuation_matches_slices() {
    let expected = ts_continuation_case(&[u64::MAX]);
    for budgets in [&[0, 1][..], &[1][..], &[2][..], &[7][..], &[1000][..]] {
        assert_eq!(ts_continuation_case(budgets), expected);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn random_budget_sequences_preserve_rust_outcome(budgets in proptest::collection::vec(0u64..12, 1..8)) {
        let mut budgets = budgets;
        budgets.push(1);
        let expected = rust_case(&mut common::pico(), Case::Spawn, &[u64::MAX]);
        prop_assert_eq!(rust_case(&mut common::pico(), Case::Spawn, &budgets), expected);
    }
}
#[cfg(feature = "ts")]
fn ts_case<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized>(
    board: &mut B,
    source: &str,
    limit: u64,
    budgets: &[u64],
) -> (serde_json::Value, String) {
    let compiled = essiun_scenario::ts::compile(source, "resume.ts").unwrap();
    let run =
        essiun_scenario::ts::TsRun::start(board, session(), config(limit), compiled, |_, _| Ok(()));
    let (outcome, run) = drive(board, run, budgets);
    result(outcome, run.finish(board).unwrap())
}
#[cfg(feature = "ts")]
#[test]
fn ts_cases_match_across_budgets() {
    let cases = [
        (
            "export default async function(s) { s.gpio(2).set(true); await s.wait(s.gpio(25).rise(), {within:'64ns'}); await s.sleep('72ns'); }",
            100,
        ),
        (
            "export default async function(s) { await s.wait(s.gpio(25).rise(), {within:'16ns'}); }",
            100,
        ),
        (
            "export default async function(s) { s.monitor.never(s.gpio(25).rise()); s.gpio(2).set(true); await s.sleep('240ns'); }",
            100,
        ),
        (
            "export default async function(s) { await s.sleep('2us'); }",
            20,
        ),
        (
            "export default async function(s) { await s.sleep('2us'); }",
            0,
        ),
        (
            "export default async function(s) { await new Promise(() => {}); }",
            100,
        ),
        (
            "export default async function(s) {\n throw new Error('source site');\n }",
            100,
        ),
        (
            "export default async function(s) { s.uart(0).send('xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx', 9600); await s.sleep('240ns'); }",
            100,
        ),
        (
            "export default async function(s) { s.spawn(async () => { await s.sleep('136ns'); s.log('spawn'); }); await s.sleep('72ns'); }",
            100,
        ),
    ];
    for (source, limit) in cases {
        let expected = ts_case(&mut common::pico(), source, limit, &[u64::MAX]);
        if source.contains("source site") {
            assert_eq!(expected.0["failure"]["kind"], "ScriptError");
            assert_eq!(expected.0["failure"]["site"]["line"], 2);
        }
        for budgets in [&[0, 1][..], &[1][..], &[2][..], &[7][..], &[1000][..]] {
            assert_eq!(
                ts_case(&mut common::pico(), source, limit, budgets),
                expected,
                "{source} {budgets:?}"
            );
        }
    }
    let source = "export default async function(s) { await s.sleep('2us'); }";
    assert_eq!(
        ts_case(&mut common::uno(), source, 20, &[u64::MAX]),
        ts_case(&mut common::uno(), source, 20, &[1])
    );
}

#[cfg(feature = "ts")]
#[test]
fn existing_ts_runner_uses_identical_result_path() {
    let source = "export default async function(s) { s.gpio(2).set(true); await s.wait(s.gpio(25).rise(), {within:'64ns'}); await s.sleep('72ns'); }";
    let mut board = common::pico();
    let mut runner = Runner::with_session(&mut board, session(), config(100));
    let compiled = essiun_scenario::ts::compile(source, "resume.ts").unwrap();
    let outcome =
        essiun_scenario::ts::run_compiled_with_runner(&mut runner, compiled, |_, _| Ok(()));
    let report = runner.finish().unwrap();
    assert_eq!(
        result(outcome, report),
        ts_case(&mut common::pico(), source, 100, &[1])
    );
}
#[cfg(feature = "ts")]
#[test]
fn fault_requests_match_across_resume_budgets() {
    let source = "export default async function(s) { const r=s.rng('noise'); await s.sleep('24ns'); s.fault.sramXor(0x20000100, 1 << r.int(0,7)); await s.sleep('24ns'); s.fault.sramXor(0x20000101, 1 << r.int(0,7)); }";
    let expected = ts_case(&mut common::pico(), source, 100, &[u64::MAX]);
    for budgets in [&[1][..], &[0, 1][..], &[2, 7][..]] {
        assert_eq!(ts_case(&mut common::pico(), source, 100, budgets), expected);
    }
}
#[cfg(feature = "ts")]
#[test]
fn compile_diagnostics_serialize() {
    let error = essiun_scenario::ts::compile("export default function() {", "bad.ts").unwrap_err();
    let json = serde_json::to_value(&error).unwrap();
    assert_eq!(json["diagnostics"][0]["line"], 1);
    assert!(json["diagnostics"][0]["message"].is_string());
    assert!(json["diagnostics"][0]["column"].is_number());
}

#[cfg(feature = "ts")]
proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn random_budget_sequences_preserve_ts_outcome(budgets in proptest::collection::vec(0u64..12, 1..8)) {
        let mut budgets = budgets;
        budgets.push(1);
        let source = "export default async function(s) { s.spawn(async () => { await s.sleep('136ns'); s.log('spawn'); }); await s.sleep('72ns'); }";
        let expected = ts_case(&mut common::pico(), source, 100, &[u64::MAX]);
        prop_assert_eq!(ts_case(&mut common::pico(), source, 100, &budgets), expected);
    }
}
