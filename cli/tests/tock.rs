//! Tock kernel and libtock-rs examples.
use essiun_testkit::os_layer::*;
use essiun_testkit::tock::*;
use libtest_mimic::{Arguments, Failed, Trial};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

fn check_led(elf: &Path, id: &str, board: &Board) {
    // Midpoints leave room for boot latency and timer jitter around each 250 ms transition.
    let mask = 1u64 << board.led_pin;
    for (ticks, on) in [
        (board.tick_hz / 8, true),
        (3 * board.tick_hz / 8, false),
        (5 * board.tick_hz / 8, true),
    ] {
        let level = if on != board.active_low { mask } else { 0 };
        let mut check = Command::new(env!("CARGO_BIN_EXE_essiun"));
        check.arg("check").arg(elf).args([
            "--board",
            id,
            "--timeout",
            &ticks.to_string(),
            "--expect-no-halt",
            "--assert",
            &format!("(gpio_oe & {mask}) == {mask}"),
            "--assert",
            &format!("(gpio_out & {mask}) == {level}"),
        ]);
        let output = check.output().unwrap();
        assert!(
            output.status.success(),
            "{check:?}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn run_case(env: &TockEnv, case: &Case, id: &str, board: &Board) -> Result<(), String> {
    let scratch = essiun_testkit::scratch::ScratchDir::new("tock-case");
    let elf = scratch.join("image.elf");
    env.build(board, &case.app, &elf);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_essiun"));
    cmd.arg("run")
        .arg(&elf)
        .args(["--board", id, "--timeout", &board.tick_hz.to_string()]);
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
    let run = capture(&mut cmd);
    let result = check_output(case, &run);
    if result.is_ok() && case.check_led {
        check_led(&elf, id, board);
    }
    apply_known_failure(case.known_failure.get(id), result, &run)
}

fn main() {
    let args = Arguments::from_args();
    let manifest = Arc::new(load_manifest(env!("CARGO_MANIFEST_DIR")));
    let env = TockEnv::detect(env!("CARGO_MANIFEST_DIR"));
    let mut trials = vec![];
    let env = env.map(Arc::new);
    let smoke = match std::env::var("ESSIUN_TOCK_SET").as_deref() {
        Ok("smoke") => true,
        Err(_) => false,
        Ok(other) => panic!("unknown Tock set {other}"),
    };
    let names = std::env::var("ESSIUN_TOCK_CASES").ok();
    let selected: Vec<_> = names
        .iter()
        .flat_map(|s| s.split(',').map(str::trim))
        .collect();
    for name in &selected {
        assert!(
            manifest.case.iter().any(|c| c.name == *name),
            "unknown Tock case {name}"
        );
    }
    for (index, case) in manifest.case.iter().enumerate() {
        if (smoke && !case.smoke)
            || (!selected.is_empty() && !selected.contains(&case.name.as_str()))
        {
            continue;
        }
        for id in manifest.boards.keys() {
            let name = format!("{}::{id}", case.name);
            let (manifest, id, env) = (manifest.clone(), id.clone(), env.clone());
            let ignored = env.is_err();
            trials.push(
                Trial::test(name, move || {
                    let env = env.map_err(Failed::from)?;
                    let case = &manifest.case[index];
                    let board = &manifest.boards[&id];
                    run_case(&env, case, &id, board).map_err(Failed::from)
                })
                .with_ignored_flag(ignored),
            );
        }
    }
    if let Err(reason) = &env {
        eprintln!("tock cases ignored: {reason}");
    }
    libtest_mimic::run(&args, trials).exit();
}
