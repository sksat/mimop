use std::process::Command;

#[test]
fn runs_nucleo_g071_hello() {
    let Some(elf) = essiun_testkit::firmware::build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-g071-hello");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-g071rb",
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
    assert_eq!(output.stdout, b"Hello from G071\r\n");
}
