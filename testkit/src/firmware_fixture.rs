//! Phase S-3 firmware fixture runner.
//!
//! Loads a TOML fixture file describing a firmware test case plus a
//! list of Layer 2 assertion expressions, then runs them against a
//! live [`essiun_core::board::BoardSystem`]. The same schema is shared
//! with the CLI `--fixture` flag (`cli/src/assert_cmd.rs`), so a fixture
//! can be exercised both from `cargo test` and from
//! `essiun check --fixture path.toml`.
//!
//! This module only handles parsing + evaluation. It deliberately does
//! *not* own the board: callers (which know which concrete SoC to use)
//! supply a pre-populated `Box<dyn BoardSystem>`. Wiring from fixture
//! `board = "pico"` strings to `PicoSystem::new()` etc. happens in the
//! test that consumes the fixture.

use essiun_core::assert_dsl::{self, AssertContext, Expr, MemWidth, Value};
use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;

use serde::Deserialize;

// ---------------------------------------------------------------------------
// Fixture schema (mirrors `cli/src/assert_cmd.rs::FixtureFile`)
// ---------------------------------------------------------------------------

/// TOML schema for a firmware fixture file. See DESIGN.md §13.7 "Phase
/// S-3 D. Fixture ファイル形式".
///
/// `#[serde(deny_unknown_fields)]` is set so typos (`run_untill_tick`,
/// `assertions` instead of `assertion`) fail loudly at parse time with
/// a location-pointing error, rather than silently deserializing to
/// the `#[serde(default)]` value and producing misleading downstream
/// errors.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureFile {
    /// Firmware file path, relative to the fixture file's directory.
    /// Consumers may interpret this as an ELF, raw binary, or a symbolic
    /// name for a firmware built by `essiun_testkit::firmware::*`.
    pub firmware: String,

    /// Board profile (`"pico"`, `"arduino-uno"`, etc.). Consumers decide
    /// the mapping from string to concrete board type.
    #[serde(default = "default_board")]
    pub board: String,

    /// Run until this virtual tick count. Mutually exclusive with
    /// `run_steps`. The testkit runner honors this field; the CLI
    /// `--fixture` path ignores it in favor of `--timeout` / `--steps`.
    #[serde(default)]
    pub run_until_tick: Option<u64>,

    /// Run for this many scheduler steps. Mutually exclusive with
    /// `run_until_tick`. See `run_until_tick` for CLI semantics.
    #[serde(default)]
    pub run_steps: Option<u64>,

    #[serde(default, rename = "assertion")]
    pub assertions: Vec<FixtureAssertion>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureAssertion {
    #[serde(default)]
    pub name: Option<String>,
    pub expr: String,
}

fn default_board() -> String {
    "pico".to_string()
}

impl FixtureFile {
    /// Parse a fixture from a TOML string.
    pub fn from_toml_str(src: &str) -> Result<Self, String> {
        toml::from_str(src).map_err(|e| format!("invalid fixture TOML: {}", e))
    }

    /// Parse a fixture from a file path.
    pub fn from_path(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let src = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {}", path.display(), e))?;
        Self::from_toml_str(&src)
    }
}

// ---------------------------------------------------------------------------
// Assertion parsing + evaluation
// ---------------------------------------------------------------------------

/// A parsed assertion ready for evaluation.
#[derive(Debug, Clone)]
pub struct ParsedAssertion {
    pub name: Option<String>,
    pub source: String,
    pub expr: Expr,
}

/// Parse every assertion in `fixture.assertions` into [`ParsedAssertion`]s.
/// Errors out on the first parse failure, so a broken fixture does not
/// silently drop assertions.
pub fn parse_assertions(fixture: &FixtureFile) -> Result<Vec<ParsedAssertion>, String> {
    fixture
        .assertions
        .iter()
        .map(|a| {
            let expr = assert_dsl::parse(&a.expr)
                .map_err(|e| format!("parse error in '{}': {}", a.expr, e))?;
            Ok(ParsedAssertion {
                name: a.name.clone(),
                source: a.expr.clone(),
                expr,
            })
        })
        .collect()
}

/// Single assertion evaluation outcome. Kept separate from `Result` so
/// that a failed assertion (expression evaluated to `false`) is
/// distinguishable from a parse / lookup error.
#[derive(Debug, Clone)]
pub enum AssertionOutcome {
    Passed,
    Failed { reason: String },
}

/// Evaluate one parsed assertion against a context.
pub fn evaluate_assertion(
    assertion: &ParsedAssertion,
    ctx: &dyn AssertContext,
) -> AssertionOutcome {
    match assert_dsl::eval(&assertion.expr, ctx) {
        Ok(Value::Bool(true)) => AssertionOutcome::Passed,
        Ok(Value::Bool(false)) => AssertionOutcome::Failed {
            reason: "evaluated to false".to_string(),
        },
        Ok(Value::Int(_)) => AssertionOutcome::Failed {
            reason: "assertion must evaluate to bool, got int".to_string(),
        },
        Err(e) => AssertionOutcome::Failed {
            reason: format!("evaluation error: {}", e),
        },
    }
}

/// Evaluate every assertion against a context and collect failures.
/// Returns the list of `(assertion, reason)` pairs for every assertion
/// that did *not* pass. An empty return value means the fixture passed.
pub fn evaluate_all<'a>(
    assertions: &'a [ParsedAssertion],
    ctx: &dyn AssertContext,
) -> Vec<(&'a ParsedAssertion, String)> {
    let mut failures = Vec::new();
    for a in assertions {
        if let AssertionOutcome::Failed { reason } = evaluate_assertion(a, ctx) {
            failures.push((a, reason));
        }
    }
    failures
}

// ---------------------------------------------------------------------------
// BoardAssertContext — default adapter over `dyn BoardSystem`
// ---------------------------------------------------------------------------

/// [`AssertContext`] adapter over any [`BoardSystem`]. Resolves
/// registers via `cpu_registers().get(name)`, memory via `read_memory`,
/// and surfaces `halted`, `tick`, `gpio_out`, `gpio_oe`.
///
/// This is the test-side counterpart to `cli::assert_cmd::CliAssertContext`.
/// Both implementations derive from the same `BoardSystem` trait, so
/// any test that works in one path works in the other.
pub struct BoardAssertContext<'a> {
    board: &'a dyn BoardSystem,
    registers: Box<dyn essiun_core::board::Registers>,
    halted: bool,
    tick: u64,
    gpio_out: u64,
    gpio_oe: u64,
}

impl<'a> BoardAssertContext<'a> {
    pub fn new(board: &'a dyn BoardSystem) -> Self {
        let registers = board.cpu_registers();
        let halted = board.is_halted();
        let tick = board.current_tick().0;
        let gpio = board.gpio_output_state();
        Self {
            board,
            registers,
            halted,
            tick,
            gpio_out: gpio.output,
            gpio_oe: gpio.output_enable,
        }
    }
}

impl<'a> AssertContext for BoardAssertContext<'a> {
    fn lookup_var(&self, name: &str) -> Option<Value> {
        match name {
            "halted" => Some(Value::Bool(self.halted)),
            "tick" => Some(Value::Int(self.tick)),
            "gpio_out" => Some(Value::Int(self.gpio_out)),
            "gpio_oe" => Some(Value::Int(self.gpio_oe)),
            other => self.registers.get(other).map(|r| Value::Int(r.as_u64())),
        }
    }

    fn lookup_memory(&self, addr: u64, width: MemWidth) -> Option<u64> {
        self.board.read_memory(addr, width)
    }
}

// ---------------------------------------------------------------------------
// Convenience: drive a board with the fixture's run-limit settings
// ---------------------------------------------------------------------------

/// Honor the fixture's `run_until_tick` / `run_steps` fields by stepping
/// the supplied board accordingly. Exactly one of the two fields must
/// be set; otherwise the fixture is rejected with an error.
pub fn run_board_per_fixture(
    board: &mut dyn BoardSystem,
    fixture: &FixtureFile,
) -> Result<(), String> {
    match (fixture.run_until_tick, fixture.run_steps) {
        (Some(_), Some(_)) => {
            Err("fixture must set at most one of `run_until_tick` / `run_steps`".to_string())
        }
        (Some(tick), None) => {
            board.run_until(Tick(tick));
            Ok(())
        }
        (None, Some(steps)) => {
            for _ in 0..steps {
                if board.is_halted() {
                    break;
                }
                if !board.step_one() {
                    break;
                }
            }
            Ok(())
        }
        (None, None) => Err("fixture must set either `run_until_tick` or `run_steps`".to_string()),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_parses_assertion_list() {
        let src = r#"
            firmware = "store42.elf"
            board = "pico"
            run_until_tick = 500

            [[assertion]]
            name = "r0 is 42"
            expr = "r0 == 42"

            [[assertion]]
            expr = "!halted"
        "#;
        let f = FixtureFile::from_toml_str(src).unwrap();
        assert_eq!(f.firmware, "store42.elf");
        assert_eq!(f.board, "pico");
        assert_eq!(f.run_until_tick, Some(500));
        assert_eq!(f.assertions.len(), 2);
        assert_eq!(f.assertions[0].name.as_deref(), Some("r0 is 42"));
    }

    #[test]
    fn fixture_default_board_is_pico() {
        let src = r#"
            firmware = "foo.elf"
            run_steps = 10
        "#;
        let f = FixtureFile::from_toml_str(src).unwrap();
        assert_eq!(f.board, "pico");
        assert_eq!(f.run_steps, Some(10));
        assert_eq!(f.run_until_tick, None);
    }

    #[test]
    fn parse_assertions_reports_bad_expr() {
        let fixture = FixtureFile {
            firmware: "x.elf".to_string(),
            board: "pico".to_string(),
            run_until_tick: Some(100),
            run_steps: None,
            assertions: vec![FixtureAssertion {
                name: None,
                expr: "r0 == ".to_string(),
            }],
        };
        let err = parse_assertions(&fixture).unwrap_err();
        assert!(err.contains("parse error"));
    }
}
