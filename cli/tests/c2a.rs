//! The C2A example of monazite on the NUCLEO-H753ZI (docs/running-applications.md, C2A).
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(command: &mut Command) -> std::process::Output {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn build(root: &Path) -> PathBuf {
    let example = root.join("third_party/monazite/c2a-example");
    assert!(
        example.join("src/src_core/c2a_core_main.h").exists(),
        "git submodule update --init third_party/monazite && \
         git -C third_party/monazite submodule update --init"
    );
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("c2a");
    // The example pins its own toolchain. A cargo started by rustup would keep ours.
    run(Command::new("cargo")
        .args(["build", "--release", "--locked"])
        .current_dir(example.join("monazite"))
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("CARGO")
        .env("CARGO_TARGET_DIR", &target));
    target.join("thumbv7em-none-eabihf/release/monazite")
}

// The input is a recording of C2A DevTools that sends MOBC.NOP and
// MOBC.TG_GENERATE_RT_TLM 0xf0, as TC transfer frames.
#[test]
#[ignore = "needs third_party/monazite, arm-none-eabi-gcc and CMake"]
fn ground_commands_are_executed_and_telemetry_returns() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let elf = build(root);
    let telemetry = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("c2a-telemetry.bin");
    let output = run(Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(&elf)
        .args(["--board", "nucleo-h753zi", "--timeout", "30s", "--rtt"])
        .arg("--input")
        .arg(root.join("mimop/tests/fixtures/c2a_commands.toml"))
        .arg("--uart")
        .arg(format!("0=file:{}", telemetry.display())));
    let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    let mut states: Vec<_> = text
        .lines()
        .filter_map(|l| l.split_once("CMD: GS"))
        .collect();
    states.dedup();
    let states: Vec<_> = states.iter().map(|(_, state)| state.trim()).collect();
    assert_eq!(
        states,
        [
            "0, RT   0, Ack  0, ID 0x00, Sts 0, EC 0",
            "1, RT   0, Ack  0, ID 0x00, Sts 0, EC 0",
            "2, RT   0, Ack  0, ID 0x1E, Sts 0, EC 0",
        ]
    );

    // AOS transfer frames of 444 bytes (CCSDS 732.0-B §4.1.2).
    let bytes = std::fs::read(telemetry).unwrap();
    assert!(!bytes.is_empty() && bytes.len().is_multiple_of(444));
    for (n, frame) in bytes.chunks(444).enumerate() {
        assert_eq!(frame[2..5], (n as u32).to_be_bytes()[1..], "frame counter");
    }
}
