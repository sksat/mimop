pub use crate::os_layer::{Input, KnownFailure, Run};
use crate::os_layer::{apply_known_failure, check_clean_exit, check_console, check_warning_kinds};
use regex::Regex;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub boards: BTreeMap<String, Board>,
    pub case: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub led_pin: u8,
    #[serde(default)]
    pub active_low: bool,
    pub zephyr: String,
    pub tick_hz: u64,
    pub hello: String,
    /// Operating-limit kinds stock Zephyr violates on this board; their
    /// presence selects `--op-limits warn` and they must all be reported.
    #[serde(default)]
    pub op_limits: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalogInput {
    pub adc: u8,
    pub volts: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    pub app: String,
    #[serde(default)]
    pub smoke: bool,
    #[serde(default)]
    pub check_led: bool,
    #[serde(default)]
    pub skip: Vec<String>,
    #[serde(default)]
    pub skip_on: Vec<BoardSkips>,
    #[serde(default)]
    pub cmake_args: Vec<String>,
    /// Devicetree overlay in `tests/zephyr/overlays`.
    pub overlay: Option<String>,
    /// Board-specific replacements for the default overlay.
    #[serde(default)]
    pub overlay_on: BTreeMap<String, String>,
    pub seconds: f64,
    #[serde(default)]
    pub ztest: bool,
    #[serde(default)]
    pub expect: Vec<String>,
    #[serde(default)]
    pub forbid: Vec<String>,
    #[serde(default)]
    pub input: Vec<Input>,
    #[serde(default)]
    pub analog: Vec<AnalogInput>,
    #[serde(default)]
    pub op_limits: Vec<String>,
    pub boards: Option<Vec<String>>,
    #[serde(default)]
    pub not_applicable: BTreeMap<String, String>,
    #[serde(default)]
    pub known_failure: BTreeMap<String, KnownFailure>,
}

impl Case {
    pub fn overlay_for(&self, id: &str) -> Option<&str> {
        self.overlay_on
            .get(id)
            .or(self.overlay.as_ref())
            .map(String::as_str)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSkips {
    pub boards: Vec<String>,
    pub tests: Vec<String>,
}

fn summary(lines: &[&str], allowed: &[String]) -> Result<(), String> {
    let start = lines
        .iter()
        .position(|l| *l == "------ TESTSUITE SUMMARY START ------")
        .ok_or("missing summary start")?;
    let rest = &lines[start + 1..];
    let end = rest
        .iter()
        .position(|l| *l == "------ TESTSUITE SUMMARY END ------")
        .ok_or("missing summary end")?;
    // ztest.c emits each suite immediately before its verbose test rows.
    let header = Regex::new(concat!(
        r"^SUITE (PASS|SKIP|FAIL) - +[\d.]+% \[([^]]+)\]: ",
        r"pass = (\d+), fail = (\d+), skip = (\d+), total = (\d+) "
    ))
    .unwrap();
    let row = Regex::new(r"^ - (PASS|SKIP|FAIL) - \[([^]]+)\] ").unwrap();
    let mut failed = Vec::new();
    let mut skipped = BTreeSet::new();
    let mut tests = BTreeSet::new();
    let mut rows = rest[..end].iter().peekable();
    while let Some(line) = rows.next() {
        let suite = header
            .captures(line)
            .ok_or_else(|| format!("invalid suite: {line}"))?;
        let before = failed.len();
        let mut pass = 0usize;
        let mut skip = 0usize;
        while let Some(line) = rows.next_if(|l| !l.starts_with("SUITE ")) {
            let test = row
                .captures(line)
                .ok_or_else(|| format!("invalid test: {line}"))?;
            let name = test.get(2).unwrap().as_str();
            if !name.starts_with(&format!("{}.", &suite[2])) || !tests.insert(name) {
                return Err(format!("unexpected test {name}"));
            }
            if &test[1] == "SKIP" {
                skipped.insert(name);
                skip += 1;
            } else if &test[1] == "FAIL" {
                failed.push(name);
            } else {
                pass += 1;
            }
        }
        let failures = failed.len() - before;
        if suite[3] != pass.to_string()
            || suite[4] != failures.to_string()
            || suite[5] != skip.to_string()
            || suite[6] != (pass + skip + failures).to_string()
            || (&suite[1] == "SKIP" && pass > 0)
            || (&suite[1] == "FAIL") != (failures > 0)
        {
            return Err(format!("inconsistent suite: {line}"));
        }
    }
    if tests.is_empty() {
        return Err("empty ztest summary".into());
    }
    if skipped != allowed.iter().map(String::as_str).collect() {
        return Err(format!("skipped {skipped:?}, expected {allowed:?}"));
    }
    if !failed.is_empty() {
        return Err(format!("{} failed: {}", failed.len(), failed.join(", ")));
    }
    let failure = Regex::new(r"^\s*(?:SUITE |- )?FAIL -|PROJECT EXECUTION FAILED").unwrap();
    if let Some(line) = lines.iter().find(|l| failure.is_match(l)) {
        return Err((*line).into());
    }
    if !rest[end + 1..].contains(&"PROJECT EXECUTION SUCCESSFUL") {
        return Err("missing PROJECT EXECUTION SUCCESSFUL".into());
    }
    Ok(())
}

pub fn judge(case: &Case, id: &str, board: &Board, run: &Run) -> Result<(), String> {
    let known = case.known_failure.get(id);

    apply_known_failure(known, evaluate(case, id, board, run), run)
}

fn evaluate(case: &Case, id: &str, board: &Board, run: &Run) -> Result<(), String> {
    let lines = check_clean_exit(run)?;
    check_console(
        &lines,
        &case.expect,
        &case.forbid,
        &[("{hello}", &board.hello)],
    )?;
    check_warning_kinds(
        &run.stderr,
        "warning: operating condition: ",
        "operating-limit",
        &[board.op_limits.as_slice(), &case.op_limits].concat(),
    )?;
    if case.ztest {
        let mut allowed = case.skip.clone();
        for group in &case.skip_on {
            if group.boards.iter().any(|b| b == id) {
                allowed.extend_from_slice(&group.tests);
            }
        }
        summary(&lines, &allowed)?;
    } else if run.stdout.contains("ZEPHYR FATAL ERROR") {
        return Err("ZEPHYR FATAL ERROR".into());
    }
    Ok(())
}
