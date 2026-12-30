use std::path::PathBuf;

use clap::Args;

use crate::assert_cmd::{
    CliAssertContext, FixtureFile, ParsedAssertion, evaluate_assertion, parse_assertion,
    parse_fixture,
};
use crate::output;
use crate::run::{self, RunArgs};

#[derive(Args, Clone)]
pub struct CheckArgs {
    #[command(flatten)]
    pub run_args: RunArgs,

    /// Assert UART0 output equals this string exactly.
    #[arg(long)]
    pub expect_uart: Option<String>,

    /// Assert UART0 output contains this string.
    #[arg(long)]
    pub expect_uart_contains: Option<String>,
    /// Assert USB serial output equals this string.
    #[arg(long)]
    pub expect_usb: Option<String>,
    /// Assert USB serial output contains this string.
    #[arg(long)]
    pub expect_usb_contains: Option<String>,

    /// Phase S-3 assertion DSL expression. May be given multiple times;
    /// every assertion must evaluate to `true` for the check to pass.
    /// See DESIGN.md §13.7 for the grammar.
    ///
    /// Examples:
    ///   --assert 'r0 == 42'
    ///   --assert 'memory_u32[0x20010000] == 0xDEADBEEF'
    ///   --assert '!halted && tick < 100000'
    #[arg(long = "assert", value_name = "EXPR")]
    pub assertions: Vec<String>,

    /// Load assertions from a TOML fixture file. May be given multiple
    /// times; all assertions from all fixtures must pass. When a fixture
    /// is used, the `--assert` values (if any) are merged into its list.
    /// Fixture component = ["SPEC", ...] entries append after --component in fixture order.
    #[arg(long = "fixture", value_name = "PATH")]
    pub fixtures: Vec<PathBuf>,

    /// Expect the system to halt.
    #[arg(long)]
    pub expect_halt: bool,

    /// Expect no halt; with --semihosting, an exit is a clean stop and nonzero firmware status fails the check.
    #[arg(long)]
    pub expect_no_halt: bool,
}

struct Failure {
    check: String,
    expected: String,
    actual: String,
}

/// `mimop check`. Returns the process exit code: 0 when every check
/// passes, 1 when a check fails, 2 for invalid input or a failed run.
pub fn cmd_check(args: &CheckArgs) -> i32 {
    if let Err(error) = run::validate_state_options(&args.run_args, true) {
        eprintln!("error: {error}");
        return 2;
    }
    let mut merged = args.clone();
    let parsed_assertions = match parse_assertions(&mut merged) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let args = &merged;
    if !args.run_args.component.is_empty() && args.run_args.load_state.is_some() {
        eprintln!("error: fixture components cannot be used with --load-state");
        return 2;
    }
    if args.run_args.semihosting {
        return cmd_check_semihosting(args, &parsed_assertions);
    }
    let mut checked = None;
    let (board, result, scenario) = match run::execute(&args.run_args, |board, uart, usb| {
        let failures = evaluate_checks(args, &parsed_assertions, board, uart, usb);
        let failed = !failures.0.is_empty()
            || !failures.1.is_empty()
            || args.expect_halt != board.is_halted();
        checked = Some(failures);
        failed
    }) {
        Ok(r) => r,
        Err(failure) => return failure.exit_code,
    };

    let (mut failures, assertion_failures) = checked.unwrap_or_else(|| {
        evaluate_checks(
            args,
            &parsed_assertions,
            board.as_ref(),
            &result.uart0_tx,
            &[],
        )
    });

    // Halt expectations: default to failing on unexpected halt.
    if args.expect_halt && !result.halted {
        failures.push(Failure {
            check: "expect-halt".to_string(),
            expected: "halted".to_string(),
            actual: "running".to_string(),
        });
    }
    if !args.expect_halt && result.halted {
        failures.push(Failure {
            check: if args.expect_no_halt {
                "expect-no-halt"
            } else {
                "unexpected-halt"
            }
            .to_string(),
            expected: "running".to_string(),
            actual: format!(
                "halted{}",
                result
                    .halt_reason
                    .as_ref()
                    .map(|r| format!(": {}", r))
                    .unwrap_or_default()
            ),
        });
    }

    failures.extend(assertion_failures);

    if failures.is_empty() && run::scenario_passed(&scenario) {
        if args.run_args.verbose {
            output::print_summary(&result);
        }
        0
    } else {
        eprintln!("FAILED: {} assertion(s) failed", failures.len());
        for f in &failures {
            eprintln!(
                "  [{}] expected: {}, actual: {}",
                f.check, f.expected, f.actual
            );
        }
        output::print_lockup(&result);
        if args.run_args.verbose {
            output::print_summary(&result);
        }
        1
    }
}

fn cmd_check_semihosting(args: &CheckArgs, assertions: &[ParsedAssertion]) -> i32 {
    let outcome = match crate::semihost_cmd::execute_run(&args.run_args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let (mut failures, assertion_failures) =
        evaluate_checks(args, assertions, outcome.board.as_ref(), &outcome.uart, &[]);
    failures.extend(assertion_failures);
    let passed = if args.expect_halt {
        outcome.halted && !outcome.exited && outcome.status == 101
    } else {
        outcome.exited && !outcome.halted && outcome.status == 0
    };
    let failed = !passed || !failures.is_empty();
    for f in &failures {
        eprintln!(
            "  [{}] expected: {}, actual: {}",
            f.check, f.expected, f.actual
        );
    }
    if failed {
        eprintln!(
            "FAILED: check --semihosting (firmware status {})",
            outcome.status
        );
        1
    } else {
        0
    }
}

fn parse_assertions(args: &mut CheckArgs) -> Result<Vec<ParsedAssertion>, String> {
    // Parse before running firmware, including fixture expressions.
    let fixture_assertions = load_fixture_assertions(&args.fixtures, &mut args.run_args)?;
    let mut assertions = args
        .assertions
        .iter()
        .map(|expr| parse_assertion(expr, None))
        .collect::<Result<Vec<_>, _>>()?;
    assertions.extend(fixture_assertions);
    Ok(assertions)
}

fn evaluate_checks(
    args: &CheckArgs,
    assertions: &[ParsedAssertion],
    board: &dyn run::CliBoard,
    uart: &[u8],
    usb: &[u8],
) -> (Vec<Failure>, Vec<Failure>) {
    let mut failures = Vec::new();
    for (name, bytes, exact, contains) in [
        ("uart", uart, &args.expect_uart, &args.expect_uart_contains),
        ("usb", usb, &args.expect_usb, &args.expect_usb_contains),
    ] {
        let actual = String::from_utf8_lossy(bytes);
        if let Some(expected) = exact
            && actual != *expected
        {
            failures.push(Failure {
                check: format!("expect-{name}"),
                expected: format!("{:?}", expected),
                actual: format!("{:?}", actual),
            });
        }
        if let Some(expected) = contains
            && !actual.contains(expected.as_str())
        {
            failures.push(Failure {
                check: format!("expect-{name}-contains"),
                expected: format!("contains {:?}", expected),
                actual: format!("{:?}", actual),
            });
        }
    }
    let ctx = CliAssertContext::new(board);
    let mut assertion_failures = Vec::new();
    for assertion in assertions {
        if let Err(reason) = evaluate_assertion(assertion, &ctx) {
            let label = assertion
                .name
                .as_ref()
                .map(|n| format!("assert '{}'", n))
                .unwrap_or_else(|| format!("assert '{}'", assertion.source));
            assertion_failures.push(Failure {
                check: label,
                expected: assertion.source.clone(),
                actual: reason,
            });
        }
    }
    (failures, assertion_failures)
}

fn load_fixture_assertions(
    paths: &[PathBuf],
    run: &mut RunArgs,
) -> Result<Vec<ParsedAssertion>, String> {
    let mut out = Vec::new();
    for path in paths {
        let src = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read fixture {}: {}", path.display(), e))?;
        let fixture: FixtureFile =
            parse_fixture(&src).map_err(|e| format!("in {}: {}", path.display(), e))?;
        run.component.extend(
            fixture
                .component
                .into_iter()
                .map(mimop_components::component::ComponentSpec::Bus),
        );
        for a in fixture.assertions {
            let parsed = parse_assertion(&a.expr, a.name)
                .map_err(|e| format!("in {}: {}", path.display(), e))?;
            out.push(parsed);
        }
    }
    Ok(out)
}
