//! The CLI loads the same application vector table as the Pico board API.

use std::process::Command;

#[test]
fn run_embassy_hello_prints_first_line() {
    let Some(fw) = mimop_testkit::firmware::build_embassy(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("embassy");
    let path = dir.join("firmware.elf");
    std::fs::write(&path, fw.hello).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "pico",
            "--timeout",
            "16500000tick",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"embassy up\r\n");
}
