use std::{fs, process::Command};
#[path = "support/arm.rs"]
mod arm;

// RP2040 §§2.11.2 and 2.15. The external clock survives a state handoff.
#[test]
fn gpin_project_and_cli_agree() {
    let dir = mimop_testkit::scratch::ScratchDir::new("gpin");
    let fw = dir.path().join("spin.elf");
    fs::write(
        &fw,
        arm::arm_elf_image(0x20000000, 0x20040000, &[0xe7fe, 0], &[]),
    )
    .unwrap();
    fs::write(
        dir.path().join("mimop.toml"),
        r#"format_version = 1
name = "Clock"
[[boards]]
id = "main"
type = "pico"
firmware = "spin.elf"
gpin0_hz = 32768
gpin1_hz = 1000
"#,
    )
    .unwrap();
    let mut states = Vec::new();
    for i in 0..3 {
        let file = dir.path().join(format!("{i}.state"));
        let mut c = Command::new(env!("CARGO_BIN_EXE_mimop"));
        c.arg("run").arg(if i == 0 { dir.path() } else { &fw });
        if i == 1 {
            c.args(["--gpin0-hz", "32768", "--gpin1-hz", "1000"]);
        }
        let out = c
            .args(["--steps", "10", "--save-state"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        states.push(fs::read(file).unwrap());
    }
    assert!(states[0] == states[1]);
    assert!(states[1] != states[2]);
}
