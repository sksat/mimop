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
            "nucleo-h753zi",
        ] {
            assert!(error.contains(name), "{error}");
        }
    }
}

#[test]
fn explicit_mco_conflicts_with_load_state() {
    // A restored state keeps its saved HSE wiring, so an explicit setting
    // would be silently dropped; clap rejects it instead.
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            "--board",
            "nucleo-f411re",
            "--st-link-mco",
            "off",
            "--load-state",
            "missing.state",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("--st-link-mco") && error.contains("--load-state"),
        "{error}"
    );
}

#[test]
fn test_runner_has_no_nucleo_only_options() {
    // test-runner only runs semihosting boards, where neither option can act.
    // Its trailing firmware argument accepts hyphenated values, so an unknown
    // flag fails as the firmware path rather than as a clap usage error.
    for flag in [["--st-link-mco", "on"], ["--op-limits", "strict"]] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_essiun"))
            .arg("test-runner")
            .args(flag)
            .arg("missing.elf")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{flag:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(flag[0]), "{flag:?}: {error}");
    }
}
