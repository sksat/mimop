#[path = "support/firmware.rs"]
mod fixture;

use std::{fs, process::Command};

#[test]
fn registered_runner() {
    let path = std::env::temp_dir().join(format!("panel-{}.elf", std::process::id()));
    let state = path.with_extension("state");
    fs::write(&path, fixture::firmware()).unwrap();
    let run = || {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_custom-board"));
        cli.arg("run");
        cli
    };
    let save = run()
        .arg(&path)
        .args(["--board", "panel", "--steps", "20", "--save-state"])
        .arg(&state)
        .output()
        .unwrap();
    assert!(
        save.status.success(),
        "{}",
        String::from_utf8_lossy(&save.stderr)
    );
    let restore = run()
        .arg("--load-state")
        .arg(&state)
        .args(["--steps", "20"])
        .output()
        .unwrap();
    let unsupported = run()
        .arg(&path)
        .args(["--board", "panel", "--semihosting"])
        .output()
        .unwrap();
    fs::remove_file(path).unwrap();
    fs::remove_file(state).unwrap();
    assert!(
        restore.status.success(),
        "{}",
        String::from_utf8_lossy(&restore.stderr)
    );
    assert!(String::from_utf8_lossy(&unsupported.stderr).contains("semihosting is not supported"));
}
