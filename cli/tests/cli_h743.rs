use std::process::Command;

#[test]
fn runs_mb1364_hello() {
    let Some(elf) = mimop_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = mimop_testkit::scratch::ScratchDir::new("cli-h743-hello");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    for board in ["nucleo-h743zi2", "nucleo-h753zi"] {
        check_hello(board, &path, &scratch.join("hello.state"));
    }
}
fn check_hello(board: &str, path: &std::path::Path, state: &std::path::Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            board,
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
    assert_eq!(output.stdout, b"hello\r\n0\r\n");

    let trace = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            board,
            "--trace-regs",
            "--steps",
            "1",
        ])
        .output()
        .unwrap();
    assert!(trace.status.success());
    assert!(String::from_utf8_lossy(&trace.stderr).contains("SP=20020000"));

    let first = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            board,
            "--timeout",
            "25000tick",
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
    let resumed = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            "--load-state",
            state.to_str().unwrap(),
            "--timeout",
            "100000tick",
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
