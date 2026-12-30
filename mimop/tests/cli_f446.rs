use std::process::Command;

#[test]
fn runs_nucleo_f446_hello() {
    let Some(elf) = mimop_testkit::firmware::build_f446_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = mimop_testkit::scratch::ScratchDir::new("cli-f446-hello");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f446re",
            "--timeout",
            "100000tick",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"Hello, Nucleo!\r\n");
    let trace = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f446re",
            "--trace-regs",
            "--steps",
            "1",
        ])
        .output()
        .unwrap();
    assert!(trace.status.success());
    assert!(String::from_utf8_lossy(&trace.stderr).contains("r0="));
}

#[test]
fn embassy_defmt_over_rtt() {
    let Some(fw) = mimop_testkit::firmware::build_f446_embassy(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let scratch = mimop_testkit::scratch::ScratchDir::new("cli-f446-rtt");
    let path = scratch.join("blinky.elf");
    std::fs::write(&path, fw.blinky).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f446re",
            "--rtt",
            "--timeout",
            "1000000tick",
        ])
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{log}");
    assert!(
        log.contains("Hello World!") && log.contains("high"),
        "{log}"
    );
}
