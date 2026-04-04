//! CLI RTT/defmt E2E tests.
//!
//! Verifies that `essiun run --rtt` correctly polls the RTT control block
//! and outputs decoded text (raw RTT or defmt) to stderr.

use std::process::{Command, Stdio};

/// Find essiun CLI binary in the target directory.
fn essiun_bin() -> Option<std::path::PathBuf> {
    let test_exe = std::env::current_exe().ok()?;
    let target_dir = test_exe.parent()?.parent()?; // target/debug/
    let bin = target_dir.join("essiun");
    if bin.exists() {
        Some(bin)
    } else {
        eprintln!(
            "essiun CLI binary not found at {:?}. Run: cargo build -p essiun-cli",
            bin
        );
        None
    }
}

/// Build firmware in the given workspace directory, returning the ELF path.
fn build_firmware(fw_dir: &std::path::Path, bin_name: &str) -> Option<std::path::PathBuf> {
    let elf_path = fw_dir
        .join("target/thumbv6m-none-eabi/release")
        .join(bin_name);
    let status = Command::new("cargo")
        .args(["build", "--release", "--bin", bin_name])
        .current_dir(fw_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    if !status.success() || !elf_path.exists() {
        return None;
    }
    Some(elf_path)
}

/// Run `essiun run <elf> --rtt --timeout <ticks>` and capture stderr output.
fn run_essiun_rtt(elf: &std::path::Path, timeout_ticks: u64) -> Option<String> {
    let bin = essiun_bin()?;
    let output = Command::new(&bin)
        .args([
            "run",
            elf.to_str()?,
            "--rtt",
            "--timeout",
            &timeout_ticks.to_string(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    Some(stderr)
}

#[test]
fn cli_rtt_outputs_hello() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fw_dir = manifest_dir.join("../soc/rp2040/tests/firmware-rtt");
    let elf = match build_firmware(&fw_dir, "rtt_hello") {
        Some(e) => e,
        None => {
            eprintln!("skipping: RTT firmware build failed (thumbv6m-none-eabi target required)");
            return;
        }
    };

    let stderr = match run_essiun_rtt(&elf, 20_000_000) {
        Some(s) => s,
        None => {
            eprintln!("skipping: essiun CLI not found");
            return;
        }
    };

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
            eprintln!("skipping: defmt firmware build failed (thumbv6m-none-eabi target required)");
            return;
        }
    };

    let stderr = match run_essiun_rtt(&elf, 20_000_000) {
        Some(s) => s,
        None => {
            eprintln!("skipping: essiun CLI not found");
            return;
        }
    };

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
