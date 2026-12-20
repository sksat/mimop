#[test]
fn pico_rejects_explicit_mco() {
    for value in ["on", "off"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_essiun"))
            .args([
                "run",
                "--board",
                "pico",
                "--st-link-mco",
                value,
                "missing.elf",
            ])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        for name in [
            "--st-link-mco",
            "nucleo-f411re",
            "nucleo-f446re",
            "nucleo-l476rg",
            "nucleo-h743zi2",
        ] {
            assert!(error.contains(name), "{error}");
        }
    }
}
