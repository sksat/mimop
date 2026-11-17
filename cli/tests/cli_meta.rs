//! Top-level `essiun --help` / `--version` output. The release workflow
//! smoke-tests every prebuilt binary with `essiun --version`, and the help
//! text is the first thing a `cargo install essiun-cli` user sees.

use std::process::Command;

fn essiun(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(args)
        .output()
        .expect("failed to spawn essiun");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn version_flag_prints_crate_version() {
    let (ok, stdout) = essiun(&["--version"]);
    assert!(ok, "essiun --version failed");
    assert_eq!(
        stdout.trim(),
        format!("essiun {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_names_every_supported_soc() {
    let (ok, stdout) = essiun(&["--help"]);
    assert!(ok, "essiun --help failed");
    for soc in ["RP2040", "RP2350", "ATmega328P"] {
        assert!(
            stdout.contains(soc),
            "--help does not mention {soc}:\n{stdout}"
        );
    }
}
