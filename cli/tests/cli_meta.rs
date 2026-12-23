//! Top-level `essiun --help` / `--version` output. The release workflow
//! smoke-tests every prebuilt binary with `essiun --version`, and the help
//! text is the first thing a `cargo install essiun` user sees.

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
    for soc in [
        "RP2040",
        "RP2350",
        "ATmega328P",
        "STM32F103",
        "STM32F411",
        "STM32F446",
        "STM32G071",
        "STM32H743",
        "STM32H753",
    ] {
        assert!(
            stdout.contains(soc),
            "--help does not mention {soc}:\n{stdout}"
        );
    }
}

#[test]
fn run_help_lists_every_input_format() {
    // Intel HEX is accepted on every board (cli/src/run.rs `is_ihex`).
    let (ok, stdout) = essiun(&["run", "--help"]);
    assert!(ok, "essiun run --help failed");
    for format in ["ELF", "raw binary", "UF2", "Intel HEX"] {
        assert!(
            stdout.contains(format),
            "run --help does not mention {format}:\n{stdout}"
        );
    }
}

#[test]
fn run_help_marks_board_support_for_debug_options() {
    let (ok, stdout) = essiun(&["run", "--help"]);
    assert!(ok, "essiun run --help failed");
    for flag in ["--gdb", "--rtt", "--bmp"] {
        // The option's entry: its `--flag` line up to the next blank line.
        let section: String = stdout
            .lines()
            .skip_while(|l| !l.trim_start().starts_with(flag))
            .take_while(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!section.is_empty(), "run --help has no {flag}:\n{stdout}");
        let support: &[&str] = match flag {
            "--gdb" => &[
                "pico",
                "blue-pill",
                "nucleo-g071rb",
                "nucleo-h743zi2",
                "nucleo-h753zi",
            ],
            "--bmp" => &["pico", "xiao-rp2040", "nucleo-h743zi2", "nucleo-h753zi"],
            _ => &["every board except arduino-uno"],
        };
        for board in support {
            assert!(
                section.contains(board),
                "{flag} help has the wrong board support:\n{section}"
            );
        }
    }
}
