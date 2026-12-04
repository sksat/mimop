//! CLI RTT/defmt E2E tests.
//!
//! Verifies that `essiun run --rtt` correctly polls the RTT control block
//! and outputs decoded text (raw RTT or defmt) to stderr.

use std::process::{Command, Stdio};

/// Build firmware in the given standalone workspace.
fn build_firmware(fw_dir: &std::path::Path, bin_name: &str) -> Option<std::path::PathBuf> {
    essiun_testkit::firmware::build_thumbv6m_firmware(fw_dir, bin_name)
}

/// Run `essiun run <elf> --rtt --timeout <ticks>` and capture stderr output.
fn run_essiun_rtt(elf: &std::path::Path, timeout_ticks: u64) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            elf.to_str().expect("ELF path is not UTF-8"),
            "--rtt",
            "--timeout",
            &timeout_ticks.to_string(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to start essiun CLI");
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn cli_rtt_outputs_hello() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fw_dir = manifest_dir.join("../soc/rp2040/tests/firmware-rtt");
    let elf = match build_firmware(&fw_dir, "rtt_hello") {
        Some(e) => e,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for RTT firmware",
            );
            return;
        }
    };

    let stderr = run_essiun_rtt(&elf, 20_000_000);

    eprintln!("CLI RTT stderr:\n{}", stderr);

    assert!(
        stderr.contains("Hello RTT!"),
        "CLI --rtt should output 'Hello RTT!' to stderr:\n{}",
        stderr
    );
}

#[test]
fn cli_defmt_decodes_output() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fw_dir = manifest_dir.join("../soc/rp2040/tests/firmware-defmt");
    let elf = match build_firmware(&fw_dir, "defmt_hello") {
        Some(e) => e,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for defmt firmware",
            );
            return;
        }
    };

    let stderr = run_essiun_rtt(&elf, 20_000_000);

    eprintln!("CLI defmt stderr:\n{}", stderr);

    assert!(
        stderr.contains("Hello defmt!"),
        "CLI --rtt should decode and output 'Hello defmt!' to stderr:\n{}",
        stderr
    );
    assert!(
        stderr.contains("answer = 42"),
        "CLI --rtt should decode and output 'answer = 42' to stderr:\n{}",
        stderr
    );
}
