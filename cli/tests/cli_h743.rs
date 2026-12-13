use std::process::Command;

#[test]
fn runs_nucleo_h743_hello() {
    let Some(elf) = essiun_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-h743-hello");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-h743zi2",
            "--timeout",
            "100000",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"hello\r\n0\r\n");

    let trace = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-h743zi2",
            "--trace-regs",
            "--steps",
            "1",
        ])
        .output()
        .unwrap();
    assert!(trace.status.success());
    assert!(String::from_utf8_lossy(&trace.stderr).contains("SP=20020000"));

    let state = scratch.join("hello.state");
    let first = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-h743zi2",
            "--timeout",
            "25000",
            "--save-state",
            state.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let resumed = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            "--load-state",
            state.to_str().unwrap(),
            "--timeout",
            "100000",
        ])
        .output()
        .unwrap();
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    assert_eq!([first.stdout, resumed.stdout].concat(), output.stdout);
}
