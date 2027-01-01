//! Top-level `mimop --help` / `--version` output. The release workflow
//! smoke-tests every prebuilt binary with `mimop --version`, and the help
//! text is the first thing a `cargo install mimop-cli` user sees.

use std::process::Command;

fn mimop(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(args)
        .output()
        .expect("failed to spawn mimop");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn version_flag_prints_crate_version() {
    let (ok, stdout) = mimop(&["--version"]);
    assert!(ok, "mimop --version failed");
    assert_eq!(
        stdout.trim(),
        format!("mimop {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_names_every_supported_soc() {
    let (ok, stdout) = mimop(&["--help"]);
    assert!(ok, "mimop --help failed");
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
    let (ok, stdout) = mimop(&["run", "--help"]);
    assert!(ok, "mimop run --help failed");
    for format in ["ELF", "raw binary", "UF2", "Intel HEX"] {
        assert!(
            stdout.contains(format),
            "run --help does not mention {format}:\n{stdout}"
        );
    }
}

#[test]
fn run_help_marks_board_support_for_debug_options() {
    let (ok, stdout) = mimop(&["run", "--help"]);
    assert!(ok, "mimop run --help failed");
    for flag in ["--gdb", "--rtt", "--bmp", "--probe-port"] {
        // The option's entry: its `--flag` line up to the next blank line.
        let section: String = stdout
            .lines()
            .skip_while(|l| !l.trim_start().starts_with(flag))
            .take_while(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!section.is_empty(), "run --help has no {flag}:\n{stdout}");
        let support: &[&str] = match flag {
            "--gdb" | "--probe-port" => &[
                "pico2",
                "xiao-rp2350",
                "pico",
                "blue-pill",
                "nucleo-g071rb",
                "nucleo-h743zi2",
                "nucleo-h753zi",
            ],
            "--bmp" => &[
                "pico",
                "xiao-rp2040",
                "blue-pill",
                "nucleo-f411re",
                "nucleo-f446re",
                "nucleo-g071rb",
                "nucleo-l476rg",
                "nucleo-h743zi2",
                "nucleo-h753zi",
            ],
            _ => &["every board except arduino-nano and arduino-uno"],
        };
        for board in support {
            assert!(
                section.contains(board),
                "{flag} help has the wrong board support:\n{section}"
            );
        }
    }
}
