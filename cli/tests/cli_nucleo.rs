use std::process::Command;
#[test]
fn runs_nucleo_firmware_and_checks_registers() {
    let Some(elf) = essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-nucleo");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--timeout",
            "60000",
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"Hello, Nucleo!\r\n");
    let check = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "check",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--timeout",
            "60000",
            "--assert",
            "!halted",
        ])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
}
