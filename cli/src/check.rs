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
    #[arg(long = "fixture", value_name = "PATH")]
    pub fixtures: Vec<PathBuf>,

    /// Expect the system to halt.
    #[arg(long)]
    pub expect_halt: bool,

    /// Expect the system NOT to halt (default if no halt expectation given).
    #[arg(long)]
    pub expect_no_halt: bool,
}

struct Failure {
    check: String,
    expected: String,
    actual: String,
}

/// Check subcommand: run firmware and verify expectations.
pub fn cmd_check(args: &CheckArgs) -> i32 {
    // --fixture files can override the --board / firmware / run limits
    // from --run_args. For now we only support CLI-supplied firmware +
    // board; fixtures contribute their assertion lists on top.
    let fixture_assertions = match load_fixture_assertions(&args.fixtures) {
        Ok(list) => list,
        Err(e) => {
            eprintln!("error: {}", e);
            return 2;
        }
    };

    // Parse all --assert expressions up-front so we fail fast on bad
    // syntax (rather than running firmware first and then failing).
    let mut parsed_assertions: Vec<ParsedAssertion> = Vec::new();
    for expr in &args.assertions {
        match parse_assertion(expr, None) {
            Ok(a) => parsed_assertions.push(a),
            Err(e) => {
                eprintln!("error: {}", e);
                return 2;
            }
        }
    }
    parsed_assertions.extend(fixture_assertions);

    let (board, result) = match run::execute(&args.run_args) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {}", e);
            return 2;
        }
    };

    let mut failures: Vec<Failure> = Vec::new();

    // UART expectations.
    if let Some(expected) = &args.expect_uart {
        let actual = String::from_utf8_lossy(&result.uart0_tx);
        if actual != *expected {
            failures.push(Failure {
                check: "expect-uart".to_string(),
                expected: format!("{:?}", expected),
                actual: format!("{:?}", actual),
            });
        }
    }
    if let Some(expected) = &args.expect_uart_contains {
        let actual = String::from_utf8_lossy(&result.uart0_tx);
        if !actual.contains(expected.as_str()) {
            failures.push(Failure {
                check: "expect-uart-contains".to_string(),
                expected: format!("contains {:?}", expected),
                actual: format!("{:?}", actual),
            });
        }
    }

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

    // Phase S-3 assertion DSL: evaluate against the live post-run board.
    let ctx = CliAssertContext::new(board.as_ref());
    for assertion in &parsed_assertions {
        if let Err(reason) = evaluate_assertion(assertion, &ctx) {
            let label = assertion
                .name
                .as_ref()
                .map(|n| format!("assert '{}'", n))
                .unwrap_or_else(|| format!("assert '{}'", assertion.source));
            failures.push(Failure {
                check: label,
                expected: assertion.source.clone(),
                actual: reason,
            });
        }
    }

    if failures.is_empty() {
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

fn load_fixture_assertions(paths: &[PathBuf]) -> Result<Vec<ParsedAssertion>, String> {
    let mut out = Vec::new();
    for path in paths {
        let src = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read fixture {}: {}", path.display(), e))?;
        let fixture: FixtureFile =
            parse_fixture(&src).map_err(|e| format!("in {}: {}", path.display(), e))?;
        for a in fixture.assertions {
            let parsed = parse_assertion(&a.expr, a.name)
                .map_err(|e| format!("in {}: {}", path.display(), e))?;
            out.push(parsed);
        }
    }
    Ok(out)
}
