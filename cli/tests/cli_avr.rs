use mimop::state::SaveState;
use mimop_arduino_uno::ArduinoUno;
use std::process::Command;

#[test]
fn avr_fuse_bytes_select_boot_address() {
    let dir = mimop_testkit::scratch::ScratchDir::new("avr-fuses");
    let fw = dir.path().join("boot.bin");
    let save = dir.path().join("boot.state");
    std::fs::write(&fw, 0xcfffu16.to_le_bytes()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(&fw)
        .args([
            "--board",
            "arduino-uno",
            "--load-addr",
            "0x7e00",
            "--hfuse",
            "0xDE",
            "--lfuse",
            "0x62",
            "--efuse",
            "0x05",
            "--lock-bits",
            "0x0f",
            "--steps",
            "2",
            "--save-state",
        ])
        .arg(&save)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut b = ArduinoUno::new();
    b.restore_state(&std::fs::read(save).unwrap()).unwrap();
    assert_eq!(b.soc().cpu.pc, 0x3f00);
    let f = b.soc().flash_controller.fuses;
    assert_eq!([f.low, f.high, f.extended, f.lock], [0x62, 0xde, 5, 15]);
    for (board, value, reason) in [
        ("pico", "0xde", "arduino-uno"),
        ("arduino-uno", "0x100", "0x"),
        ("arduino-uno", "de", "0x"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("run")
            .arg(&fw)
            .args(["--board", board, "--hfuse", value, "--steps", "1"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(reason));
    }
}

#[test]
fn timer2_clock_is_opt_in() {
    let dir = mimop_testkit::scratch::ScratchDir::new("avr-tosc");
    let fw = dir.path().join("timer.bin");
    // Select AS2 and count without division.
    let words = [0xe200u16, 0x9300, 0xb6, 0xe001, 0x9300, 0xb1, 0xcfff];
    std::fs::write(
        &fw,
        words
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("mimop.toml"),
        r#"format_version = 1
name = "Timer"
[[boards]]
id = "main"
type = "arduino-uno"
firmware = "timer.bin"
timer2_clock = "crystal"
"#,
    )
    .unwrap();
    for mode in ["absent", "cli", "project"] {
        let save = dir.path().join(format!("{mode}.state"));
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mimop"));
        cmd.arg("run");
        if mode == "project" {
            cmd.arg(dir.path());
        } else {
            cmd.arg(&fw).args(["--board", "arduino-uno"]);
        }
        if mode == "cli" {
            cmd.args(["--timer2-clock", "crystal"]);
        }
        let out = cmd
            .args(["--steps", "4000", "--save-state"])
            .arg(&save)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{err}");
        assert_eq!(err.contains("Timer2 stopped"), mode == "absent", "{err}");
        let mut b = ArduinoUno::new();
        b.restore_state(&std::fs::read(save).unwrap()).unwrap();
        assert_eq!(b.soc().timer2.tcnt == 0, mode == "absent");
    }
}
