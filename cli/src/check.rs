use clap::Args;

use crate::output;
use crate::run::{self, RunArgs, RunResult};

#[derive(Args, Clone)]
pub struct CheckArgs {
    #[command(flatten)]
    pub run_args: RunArgs,

    /// Assert UART0 output equals this string exactly
    #[arg(long)]
    pub expect_uart: Option<String>,

    /// Assert UART0 output contains this string
    #[arg(long)]
    pub expect_uart_contains: Option<String>,

    /// Assert register value (e.g. r0=42, r0=0x2A, sp=0x20042000, pc=0x20000008)
    #[arg(long, value_parser = parse_reg_expect)]
    pub expect_reg: Vec<RegExpect>,

    /// Assert GPIO output register value (hex)
    #[arg(long, value_parser = super::run::parse_hex_u64)]
    pub expect_gpio_out: Option<u64>,

    /// Expect the system to halt
    #[arg(long)]
    pub expect_halt: bool,

    /// Expect the system NOT to halt (default if no halt expectation given)
    #[arg(long)]
    pub expect_no_halt: bool,
}

#[derive(Clone, Debug)]
pub struct RegExpect {
    pub name: String,
    pub value: u32,
}

fn parse_reg_expect(s: &str) -> Result<RegExpect, String> {
    let (name, val_str) = s
        .split_once('=')
        .ok_or_else(|| format!("expected REG=VALUE, got '{}'", s))?;

    let name = name.to_lowercase();

    // Validate register name
    let valid = matches!(
        name.as_str(),
        "r0" | "r1"
            | "r2"
            | "r3"
            | "r4"
            | "r5"
            | "r6"
            | "r7"
            | "r8"
            | "r9"
            | "r10"
            | "r11"
            | "r12"
            | "sp"
            | "lr"
            | "pc"
    );
    if !valid {
        return Err(format!(
            "unknown register '{}'. Valid: r0-r12, sp, lr, pc",
            name
        ));
    }

    let value = parse_int_value(val_str)?;
    Ok(RegExpect { name, value })
}

fn parse_int_value(s: &str) -> Result<u32, String> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).map_err(|e| format!("invalid hex: {}", e))
    } else {
        s.parse::<u32>()
            .map_err(|e| format!("invalid number: {}", e))
    }
}

fn get_reg_value(result: &RunResult, name: &str) -> Option<u32> {
    result.registers.get(name).map(|v| v.as_u64() as u32)
}

struct Failure {
    check: String,
    expected: String,
    actual: String,
}

/// Check subcommand: run firmware and verify expectations.
pub fn cmd_check(args: &CheckArgs) -> i32 {
    let result = match run::execute(&args.run_args) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {}", e);
            return 2;
        }
    };

    let mut failures: Vec<Failure> = Vec::new();

    // UART expectations
    if let Some(expected) = &args.expect_uart {
        let actual = String::from_utf8_lossy(&result.uart0_tx);
        if actual != *expected {
            failures.push(Failure {
                check: "expect-uart".to_string(),
                expected: format!("{:?}", expected),
                actual: format!("{:?}", actual),
            });
        }
    }

    if let Some(expected) = &args.expect_uart_contains {
        let actual = String::from_utf8_lossy(&result.uart0_tx);
        if !actual.contains(expected.as_str()) {
            failures.push(Failure {
                check: "expect-uart-contains".to_string(),
                expected: format!("contains {:?}", expected),
                actual: format!("{:?}", actual),
            });
        }
    }

    // Register expectations
    for reg_expect in &args.expect_reg {
        match get_reg_value(&result, &reg_expect.name) {
            Some(actual) if actual != reg_expect.value => {
                failures.push(Failure {
                    check: format!("expect-reg {}={}", reg_expect.name, reg_expect.value),
                    expected: format!("0x{:08X} ({})", reg_expect.value, reg_expect.value),
                    actual: format!("0x{:08X} ({})", actual, actual),
                });
            }
            None => {
                failures.push(Failure {
                    check: format!("expect-reg {}={}", reg_expect.name, reg_expect.value),
                    expected: format!("0x{:08X} ({})", reg_expect.value, reg_expect.value),
                    actual: "register not available on this architecture".to_string(),
                });
            }
            _ => {} // matches
        }
    }

    // GPIO expectations
    if let Some(expected) = args.expect_gpio_out
        && result.gpio_out != expected
    {
        failures.push(Failure {
            check: "expect-gpio-out".to_string(),
            expected: format!("0x{:08X}", expected),
            actual: format!("0x{:08X}", result.gpio_out),
        });
    }

    // Halt expectations: default to failing on unexpected halt
    if args.expect_halt && !result.halted {
        failures.push(Failure {
            check: "expect-halt".to_string(),
            expected: "halted".to_string(),
            actual: "running".to_string(),
        });
    }
    if !args.expect_halt && result.halted {
        // Fail on unexpected halt (default behavior unless --expect-halt is given)
        failures.push(Failure {
            check: if args.expect_no_halt {
                "expect-no-halt"
            } else {
                "unexpected-halt"
            }
            .to_string(),
            expected: "running".to_string(),
            actual: format!(
                "halted{}",
                result
                    .halt_reason
                    .as_ref()
                    .map(|r| format!(": {}", r))
                    .unwrap_or_default()
            ),
        });
    }

    if failures.is_empty() {
        if args.run_args.verbose {
            output::print_summary(&result);
        }
        0
    } else {
        eprintln!("FAILED: {} assertion(s) failed", failures.len());
        for f in &failures {
            eprintln!(
                "  [{}] expected: {}, actual: {}",
                f.check, f.expected, f.actual
            );
        }
        if args.run_args.verbose {
            output::print_summary(&result);
        }
        1
    }
}
