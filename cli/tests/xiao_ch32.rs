#[test]
fn console() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    if !root.join("third_party/ch32-hal/Cargo.toml").exists() {
        return;
    }
    assert!(
        std::process::Command::new("sh")
            .arg(root.join("soc/ch32x035/tests/firmware/check.sh"))
            .output()
            .unwrap()
            .status
            .success()
    );
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(root.join("target/riscv32imc-unknown-none-elf/debug/xiao"))
        .args(["--board", "xiao-ch32x035", "--timeout", "20ms"])
        .output()
        .unwrap();
    assert!(
        result.status.success() && String::from_utf8_lossy(&result.stdout).contains("XIAO\r\n"),
        "{result:?}"
    );
}
