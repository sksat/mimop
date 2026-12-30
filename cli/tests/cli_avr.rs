use mimop_arduino_uno::ArduinoUnoSystem;
use mimop_core::state::SaveState;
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
    let mut b = ArduinoUnoSystem::new();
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
