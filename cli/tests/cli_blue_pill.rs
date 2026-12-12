use std::process::Command;

#[test]
fn hello_prints_usart1_by_default() {
    let Some(elf) = essiun_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = essiun_testkit::scratch::ScratchDir::new("cli-blue-pill");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .arg("run")
        .arg(path)
        .args(["--board", "blue-pill", "--timeout", "20000"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"hello, blue pill\r\n");
}
