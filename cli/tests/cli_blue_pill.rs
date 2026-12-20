use std::process::Command;

#[test]
fn hello_prints_usart1_by_default() {
    check_hello("blue-pill");
}

#[test]
fn bluepill_alias_runs_hello() {
    check_hello("bluepill");
}

fn check_hello(board: &str) {
    let Some(elf) = essiun_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-blue-pill");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .arg("run")
        .arg(path)
        .args(["--board", board, "--timeout", "20000"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"hello, blue pill\r\n");
}

fn run_op_limits(command: &str, extra: &[&str]) -> Option<std::process::Output> {
    let elf = essiun_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "op_limits")?;
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-blue-pill-op-limits");
    let path = scratch.join("op_limits.elf");
    std::fs::write(&path, elf).unwrap();
    Some(
        Command::new(env!("CARGO_BIN_EXE_essiun"))
            .arg(command)
            .arg(path)
            .args(["--board", "blue-pill", "--timeout", "200000"])
            .args(extra)
            .output()
            .unwrap(),
    )
}

#[test]
fn strict_op_limit_violation_halts_and_names_warn() {
    let Some(run) = run_op_limits("run", &["--op-limits", "strict"]) else {
        return;
    };
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(stderr.contains("RCC: PCLK1 exceeds 36 MHz"), "{stderr}");
    assert!(stderr.contains("--op-limits warn"), "{stderr}");
    assert!(run.stdout.is_empty());
}

#[test]
fn op_limit_warn_records_each_violation_once_and_keeps_running() {
    let Some(run) = run_op_limits("run", &[]) else {
        return;
    };
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    assert_eq!(run.stdout, b"72 MHz\r\n");
    for kind in [
        "RCC: PCLK1 exceeds 36 MHz",
        "FLASH latency below SYSCLK requirement",
    ] {
        assert_eq!(
            stderr
                .lines()
                .filter(|l| l.starts_with("warning: operating condition: ") && l.contains(kind))
                .count(),
            1,
            "{stderr}"
        );
    }
}

#[test]
fn restored_op_limit_warnings_are_not_reprinted() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-blue-pill-restore");
    let state = dir.join("warn.state");
    let Some(saved) = run_op_limits("run", &["--save-state", state.to_str().unwrap()]) else {
        return;
    };
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert!(String::from_utf8_lossy(&saved.stderr).contains("warning: operating condition:"));
    let resumed = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(["run", "--load-state"])
        .arg(state)
        .args(["--steps", "2"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert!(resumed.status.success(), "{stderr}");
    assert!(
        !stderr.contains("warning: operating condition:"),
        "{stderr}"
    );
}

#[test]
fn check_prints_default_op_limit_warnings() {
    let Some(output) = run_op_limits("check", &["--expect-no-halt"]) else {
        return;
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(
        stderr.matches("warning: operating condition:").count(),
        2,
        "{stderr}"
    );
}
