//! Zephyr samples and ztest suites as mimop test cases.
//!
//! `tests/zephyr/cases.toml` declares the boards and cases. Each (case,
//! board) pair is one trial: the application is built from the pinned
//! `third_party/zephyr` sources (see `mimop_testkit::zephyr`), run with
//! `mimop run --timeout`, and checked for clean exit and expected UART output. Plain `run` is
//! used rather than `--scenario` because the scenario runner steps one
//! instruction at a time, which makes a ztest suite about a hundred times
//! slower; Zephyr idles in WFI once a test finishes, so running to the
//! timeout costs little.
//!
//! Without the Zephyr environment every trial is ignored with the reason;
//! `MIMOP_REQUIRE_ZEPHYR=1` turns that into a failure.
//!
//! Select exact names with `MIMOP_ZEPHYR_CASES=hello_world,kernel.semaphore`
//! or the all-board smoke subset with `MIMOP_ZEPHYR_SET=smoke`.
//! `MIMOP_ZEPHYR_SHARD=2/3` keeps every third trial from the second, for CI jobs
//! that split the matrix. These intersect with each other and the single
//! positional name filter.

use libtest_mimic::{Arguments, Failed, Trial};
use mimop_testkit::zephyr::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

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
            .chain(case.overlay_on.keys())
            .chain(case.not_applicable.keys())
            .chain(case.known_failure.keys())
            .chain(case.skip_on.iter().flat_map(|group| &group.boards))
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

fn check_led(elf: &Path, id: &str, board: &Board) {
    // Blinky toggles immediately after configuring ACTIVE, then every second.
    let mask = 1u64 << board.led_pin;
    for (ticks, on) in [(board.tick_hz / 2, false), (3 * board.tick_hz / 2, true)] {
        let level = if on != board.active_low { mask } else { 0 };
        let mut check = Command::new(env!("CARGO_BIN_EXE_mimop"));
        check.arg("check").arg(elf).args([
            "--board",
            id,
            "--timeout",
            &format!("{}tick", ticks),
            "--expect-no-halt",
            "--assert",
            &format!("(gpio_oe & {mask}) == {mask}"),
            "--assert",
            &format!("(gpio_out & {mask}) == {level}"),
        ]);
        if !board.op_limits.is_empty() {
            check.args(["--op-limits", "warn"]);
        }
        let output = check.output().unwrap();
        assert!(
            output.status.success(),
            "{check:?}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn run_case(env: &ZephyrEnv, case: &Case, id: &str, board: &Board) -> Run {
    let mut cmake_args = case.cmake_args.clone();
    let overlay: Vec<_> = case
        .overlay_for(id)
        .into_iter()
        .map(|name| manifest_path().with_file_name("overlays").join(name))
        .collect();
    for path in &overlay {
        cmake_args.push(format!("-DEXTRA_DTC_OVERLAY_FILE={}", path.display()));
    }
    let elf = env.build(&ZephyrBuild {
        board: &board.zephyr,
        app: &case.app,
        cmake_args: &cmake_args,
        extra_inputs: &overlay,
    });
    if case.check_led {
        check_led(&elf, id, board);
    }
    let scratch = mimop_testkit::scratch::ScratchDir::new("zephyr-case");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mimop"));
    let ticks = (case.seconds * board.tick_hz as f64) as u64;
    cmd.arg("run")
        .arg(&elf)
        .args(["--board", id, "--timeout", &format!("{}tick", ticks)]);
    if !board.op_limits.is_empty() || !case.op_limits.is_empty() {
        cmd.args(["--op-limits", "warn"]);
    }
    if !case.input.is_empty() || !case.analog.is_empty() {
        let mut events = String::from("version = 1\n");
        for pin in &case.analog {
            events.push_str(&format!(
                "[[event]]\ntick = 0\nadc = {}\nvolts = {:?}\n",
                pin.adc, pin.volts
            ));
        }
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
    Run {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        command,
    }
}

/// `K/N` as a zero-based index and a count.
fn parse_shard(text: &str) -> Option<(usize, usize)> {
    let (k, n) = text.split_once('/')?;
    let (k, n) = (k.parse::<usize>().ok()?, n.parse().ok()?);
    (1..=n).contains(&k).then(|| (k - 1, n))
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
    let smoke = match std::env::var("MIMOP_ZEPHYR_SET").as_deref() {
        Ok("smoke") => true,
        Err(_) => false,
        Ok(other) => panic!("unknown Zephyr set {other}"),
    };
    let names = std::env::var("MIMOP_ZEPHYR_CASES").ok();
    let selected: Vec<_> = names
        .iter()
        .flat_map(|s| s.split(',').map(str::trim))
        .collect();
    for name in &selected {
        assert!(
            manifest.case.iter().any(|c| c.name == *name),
            "unknown Zephyr case {name}"
        );
    }
    for (index, case) in manifest.case.iter().enumerate() {
        if (smoke && !case.smoke)
            || (!selected.is_empty() && !selected.contains(&case.name.as_str()))
        {
            continue;
        }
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
                    judge(case, &id, board, &run).map_err(Failed::from)
                })
                .with_ignored_flag(ignored),
            );
        }
    }
    if let Ok(shard) = std::env::var("MIMOP_ZEPHYR_SHARD") {
        let (index, count) = parse_shard(&shard)
            .unwrap_or_else(|| panic!("MIMOP_ZEPHYR_SHARD must be K/N with 1 <= K <= N: {shard}"));
        trials = trials.into_iter().skip(index).step_by(count).collect();
    }
    if let Err(reason) = &env {
        eprintln!("zephyr cases ignored: {reason}");
    }
    libtest_mimic::run(&args, trials).exit();
}
