//! CLI assertion context adapter for the Phase S-3 assertion DSL.
//!
//! Bridges the core `AssertContext` trait to a live [`CliBoard`] by
//! resolving register names via `BoardSystem::cpu_registers()` and
//! memory reads via `BoardSystem::read_memory()`. Also implements
//! fixture TOML parsing and the core "evaluate a list of assertions"
//! reporting loop shared by `--assert` and `--fixture`.

use essiun_core::assert_dsl::{self, AssertContext, Expr, MemWidth, Value};

use crate::run::CliBoard;

// ---------------------------------------------------------------------------
// CliAssertContext — live view into a post-run board
// ---------------------------------------------------------------------------

/// Wraps a `&dyn CliBoard` and exposes it as an [`AssertContext`].
///
/// Variable naming conventions (v1):
/// - Registers: architecture-defined names from `cpu_registers().get(name)`
///   (e.g., RP2040 `r0`..`r12`/`sp`/`lr`/`pc`, ATmega328P `r0`..`r31`/`sp`/`pc`).
/// - `halted`: boolean system state.
/// - `tick`: current virtual tick as an unsigned integer.
/// - `gpio_out`, `gpio_oe`: GPIO output state bitmasks (MCU pin basis).
pub struct CliAssertContext<'a> {
    board: &'a dyn CliBoard,
    registers: Box<dyn essiun_core::board::Registers>,
    halted: bool,
    tick: u64,
    gpio_out: u64,
    gpio_oe: u64,
}

impl<'a> CliAssertContext<'a> {
    pub fn new(board: &'a dyn CliBoard) -> Self {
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

impl<'a> AssertContext for CliAssertContext<'a> {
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
// Assertion definition
// ---------------------------------------------------------------------------

/// A single parsed assertion. Produced by [`parse_assertion`] and reused
/// across evaluation calls — per DESIGN.md §13.7 "parser runs once at
/// startup, AST is reused".
#[derive(Debug, Clone)]
pub struct ParsedAssertion {
    pub name: Option<String>,
    pub source: String,
    pub expr: Expr,
}

/// Parse an assertion source string plus an optional human-readable
/// name. The returned [`ParsedAssertion`] can be reused across multiple
/// evaluations without re-parsing.
pub fn parse_assertion(source: &str, name: Option<String>) -> Result<ParsedAssertion, String> {
    let expr =
        assert_dsl::parse(source).map_err(|e| format!("parse error in '{}': {}", source, e))?;
    Ok(ParsedAssertion {
        name,
        source: source.to_string(),
        expr,
    })
}

/// Evaluate a parsed assertion against a context. Returns `Ok(())` if
/// the assertion holds and the expression evaluated to `true`. Returns
/// an error message describing the failure mode (type error, evaluated
/// to `false`, lookup miss, etc.) otherwise.
pub fn evaluate_assertion(
    assertion: &ParsedAssertion,
    ctx: &CliAssertContext<'_>,
) -> Result<(), String> {
    match assert_dsl::eval(&assertion.expr, ctx) {
        Ok(Value::Bool(true)) => Ok(()),
        Ok(Value::Bool(false)) => Err("evaluated to false".to_string()),
        Ok(Value::Int(_)) => Err("assertion expression must evaluate to bool, got int".to_string()),
        Err(e) => Err(format!("evaluation error: {}", e)),
    }
}

// ---------------------------------------------------------------------------
// Fixture TOML format
// ---------------------------------------------------------------------------

/// TOML fixture format for firmware assertion tests. See DESIGN.md
/// §13.7 "Phase S-3 D. Fixture ファイル形式".
///
/// Example:
/// ```toml
/// firmware = "path/to/firmware.elf"
/// board = "pico"
/// run_until_tick = 500
///
/// [[assertion]]
/// name = "r0 is 42"
/// expr = "r0 == 42"
///
/// [[assertion]]
/// expr = "!halted"
/// ```
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // `firmware` / `board` / `run_until_tick` / `run_steps` are read
// by the Phase S-3 test runner in `essiun-testkit`; the CLI `--fixture`
// path only consumes the assertion list (firmware + board are supplied
// via command-line flags). Keeping them here means both users share one
// struct and one schema. `deny_unknown_fields` so typos like
// `run_untill_tick` fail loudly at parse time.
pub struct FixtureFile {
    /// Path to the firmware file, relative to the fixture file's directory.
    pub firmware: String,

    /// Board profile to use (maps to the `--board` CLI flag). Optional;
    /// defaults to "pico" when omitted.
    #[serde(default = "default_board")]
    pub board: String,

    /// Run until this virtual tick count. Mutually exclusive with
    /// `run_steps`. The CLI `--fixture` path ignores this field in
    /// favor of the `--timeout` / `--steps` flags; the testkit runner
    /// honors it.
    #[serde(default)]
    pub run_until_tick: Option<u64>,

    /// Run for this many scheduler steps. Mutually exclusive with
    /// `run_until_tick`. See `run_until_tick` for CLI semantics.
    #[serde(default)]
    pub run_steps: Option<u64>,

    #[serde(default, rename = "assertion")]
    pub assertions: Vec<FixtureAssertion>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureAssertion {
    #[serde(default)]
    pub name: Option<String>,
    pub expr: String,
}

fn default_board() -> String {
    "pico".to_string()
}

/// Parse a fixture file from a TOML string.
pub fn parse_fixture(src: &str) -> Result<FixtureFile, String> {
    toml::from_str(src).map_err(|e| format!("invalid fixture TOML: {}", e))
}
