//! Zephyr samples and ztest suites as essiun test cases.
//!
//! `tests/zephyr/cases.toml` declares the boards and cases. Each (case,
//! board) pair is one trial: the application is built from the pinned
//! `third_party/zephyr` sources (see `essiun_testkit::zephyr`), run with
//! `essiun run --timeout`, and judged on the console output. Plain `run` is
//! used rather than `--scenario` because the scenario runner steps one
//! instruction at a time, which makes a ztest suite about a hundred times
//! slower; Zephyr idles in WFI once a test finishes, so running to the
//! timeout costs little.
//!
//! Without the Zephyr environment every trial is ignored with the reason;
//! `ESSIUN_REQUIRE_ZEPHYR=1` turns that into a failure.

use essiun_testkit::zephyr::{ZephyrBuild, ZephyrEnv, check_module_pins};
use libtest_mimic::{Arguments, Failed, Trial};
use regex::Regex;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    boards: BTreeMap<String, Board>,
    case: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Board {
    zephyr: String,
    tick_hz: u64,
    hello: String,
    /// Operating-limit kinds stock Zephyr violates on this board; their
    /// presence selects `--op-limits warn` and they must all be reported.
    #[serde(default)]
    op_limits: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    app: String,
    seconds: f64,
    #[serde(default)]
    ztest: bool,
    #[serde(default)]
    expect: Vec<String>,
    #[serde(default)]
    forbid: Vec<String>,
    #[serde(default)]
    input: Vec<Input>,
    boards: Option<Vec<String>>,
    #[serde(default)]
    not_applicable: BTreeMap<String, String>,
    #[serde(default)]
    known_failure: BTreeMap<String, String>,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Input {
    at: f64,
    text: String,
}

const ZTEST_EXPECT: &str = "^PROJECT EXECUTION SUCCESSFUL$";
const ZTEST_FORBID: [&str; 2] = ["PROJECT EXECUTION FAILED", r"^\s*-?\s*FAIL - "];

fn manifest_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/zephyr/cases.toml")
}

fn load_manifest() -> Manifest {
    let text = std::fs::read_to_string(manifest_path()).unwrap();
    let manifest: Manifest = toml::from_str(&text).unwrap_or_else(|e| panic!("cases.toml: {e}"));
    for case in &manifest.case {
        for board in case
            .boards
            .iter()
            .flatten()
            .chain(case.not_applicable.keys())
            .chain(case.known_failure.keys())
        {
            assert!(
                manifest.boards.contains_key(board),
                "case {}: unknown board {board}",
                case.name
            );
        }
    }
    manifest
}

struct Run {
    stdout: String,
    stderr: String,
    command: String,
}

/// Every pattern matches a later line than the previous one.
fn ordered_match(lines: &[&str], patterns: &[Regex]) -> Result<(), String> {
    let mut next = 0;
    for pattern in patterns {
        match lines[next..].iter().position(|l| pattern.is_match(l)) {
            Some(i) => next += i + 1,
            None => return Err(format!("expected /{pattern}/ after line {next}")),
        }
    }
    Ok(())
}

fn console_lines(stdout: &str) -> Vec<String> {
    stdout
        .split(['\n', '\r'])
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn judge(case: &Case, board: &Board, run: &Run) -> Result<(), String> {
    let expand = |p: &str| p.replace("{hello}", &regex::escape(&board.hello));
    let mut expect: Vec<String> = case.expect.iter().map(|p| expand(p)).collect();
    let mut forbid: Vec<String> = case.forbid.iter().map(|p| expand(p)).collect();
    if case.ztest {
        expect.push(ZTEST_EXPECT.into());
        forbid.extend(ZTEST_FORBID.map(String::from));
    }
    let compile = |p: &String| Regex::new(p).unwrap_or_else(|e| panic!("{}: {e}", case.name));
    let lines = console_lines(&run.stdout);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    ordered_match(&lines, &expect.iter().map(compile).collect::<Vec<_>>())?;
    for pattern in forbid.iter().map(compile) {
        if let Some(line) = lines.iter().find(|l| pattern.is_match(l)) {
            return Err(format!("forbidden /{pattern}/ matched: {line}"));
        }
    }
    let warnings: Vec<&str> = run
        .stderr
        .lines()
        .filter_map(|l| l.strip_prefix("warning: operating condition: "))
        .collect();
    for kind in &board.op_limits {
        if !warnings.iter().any(|w| w.starts_with(kind.as_str())) {
            return Err(format!("missing operating-limit warning {kind:?}"));
        }
    }
    if let Some(extra) = warnings
        .iter()
        .find(|w| !board.op_limits.iter().any(|k| w.starts_with(k.as_str())))
    {
        return Err(format!("unexpected operating-limit warning: {extra}"));
    }
    Ok(())
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

fn run_case(env: &ZephyrEnv, case: &Case, id: &str, board: &Board) -> Run {
    let elf = env.build(&ZephyrBuild {
        board: &board.zephyr,
        app: &case.app,
        cmake_args: &[],
        extra_inputs: &[],
    });
    let scratch = essiun_testkit::scratch::ScratchDir::new("zephyr-case");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_essiun"));
    let ticks = (case.seconds * board.tick_hz as f64) as u64;
    cmd.arg("run")
        .arg(&elf)
        .args(["--board", id, "--timeout", &ticks.to_string()]);
    if !board.op_limits.is_empty() {
        cmd.args(["--op-limits", "warn"]);
    }
    if !case.input.is_empty() {
        let mut events = String::from("version = 1\n");
        for input in &case.input {
            events.push_str(&format!(
                "[[event]]\ntick = {}\nuart = 0\ntext = {}\nbaud = 115200\n",
                (input.at * board.tick_hz as f64) as u64,
                toml::Value::String(input.text.clone())
            ));
        }
        let path = scratch.join("input.toml");
        std::fs::write(&path, events).unwrap();
        cmd.arg("--input").arg(path);
    }
    let command = format!("{cmd:?}");
    let out = cmd.output().unwrap();
    let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if !out.status.success() {
        stderr.push_str(&format!("\nexit status: {}", out.status));
    }
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr,
        command,
    }
}

fn main() {
    let args = Arguments::from_args();
    let manifest = Arc::new(load_manifest());
    let env = ZephyrEnv::detect(env!("CARGO_MANIFEST_DIR"));
    let mut trials = vec![];
    let pin_env = env.clone();
    trials.push(
        Trial::test("module_pins_match_west_yml", move || match &pin_env {
            Ok(env) => check_module_pins(env).map_err(Failed::from),
            Err(_) => Ok(()),
        })
        .with_ignored_flag(env.is_err()),
    );
    let env = env.map(Arc::new);
    for (index, case) in manifest.case.iter().enumerate() {
        for id in manifest.boards.keys() {
            if case.boards.as_ref().is_some_and(|b| !b.contains(id)) {
                continue;
            }
            let name = format!("{}::{id}", case.name);
            if let Some(reason) = case.not_applicable.get(id) {
                trials.push(
                    Trial::test(name, || Ok(()))
                        .with_kind(reason.clone())
                        .with_ignored_flag(true),
                );
                continue;
            }
            let (manifest, id, env) = (manifest.clone(), id.clone(), env.clone());
            let ignored = env.is_err();
            trials.push(
                Trial::test(name, move || {
                    let env = env.map_err(Failed::from)?;
                    let case = &manifest.case[index];
                    let board = &manifest.boards[&id];
                    let run = run_case(&env, case, &id, board);
                    let verdict = judge(case, board, &run);
                    match (verdict, case.known_failure.get(&id)) {
                        (Ok(()), None) | (Err(_), Some(_)) => Ok(()),
                        (Ok(()), Some(reason)) => Err(format!(
                            "known_failure passed; remove it from cases.toml ({reason})"
                        )
                        .into()),
                        (Err(why), None) => Err(format!(
                            "{why}\n$ {}\n--- console ---\n{}\n--- stderr ---\n{}",
                            run.command,
                            tail(&run.stdout, 40),
                            tail(&run.stderr, 20)
                        )
                        .into()),
                    }
                })
                .with_ignored_flag(ignored),
            );
        }
    }
    if let Err(reason) = &env {
        eprintln!("zephyr cases ignored: {reason}");
    }
    libtest_mimic::run(&args, trials).exit();
}
