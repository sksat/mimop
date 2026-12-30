//! Cargo runner contract and semihosting process status mapping.
use std::{
    io::{self, Write},
    path::Path,
};

use crate::limit::{Limit, position};
use crate::{
    errata_cmd::{self, VariantArgs},
    rtt_reader::RttReader,
    run::{Board, CliBoard, FaultPolicyArg, MmioPolicyArg, OpLimitPolicyArg, RunArgs, StLinkMco},
};
use clap::Args;
use mimop_core::{
    semihosting::{Semihost, SemihostBoard, SemihostStop, run_semihosting_until},
    time::Tick,
};
use mimop_record::time::Timeline;

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum RttMode {
    Auto,
    On,
    Off,
}

#[derive(Args)]
pub struct TestRunnerArgs {
    /// Board to emulate (default: pico)
    #[arg(long, value_enum, default_value_t = Board::Pico)]
    board: Board,

    #[command(flatten)]
    variant: VariantArgs,
    /// When to end the run: virtual time, for example 200ms or 1.5s, or clock cycles since reset, for example 100000tick. Default: 10s
    #[arg(long, value_name = "TIME|Ntick")]
    timeout: Option<Limit>,
    /// RTT output mode (default: auto, when _SEGGER_RTT exists)
    #[arg(long, value_enum, default_value_t = RttMode::Auto)]
    rtt: RttMode,
    /// Print load and stop details
    #[arg(long)]
    verbose: bool,
    /// Fault handling on RP2350 boards (default: halt, like probe-rs's
    /// HardFault vector catch; `deliver` runs the firmware's fault handlers)
    #[arg(long, value_enum)]
    fault_policy: Option<FaultPolicyArg>,
    /// Unmodelled peripheral MMIO handling (default: strict)
    #[arg(long, value_enum)]
    mmio: Option<MmioPolicyArg>,
    /// ELF firmware followed by raw arguments passed to SYS_GET_CMDLINE
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
    firmware_and_args: Vec<String>,
}

pub(crate) struct Outcome {
    pub board: Box<dyn CliBoard>,
    pub status: i32,
    pub exited: bool,
    pub halted: bool,
    pub uart: Vec<u8>,
}

fn quote_arg(arg: &str) -> String {
    if arg.is_empty()
        || arg
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'')
    {
        format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        arg.to_owned()
    }
}

fn cmdline(path: &Path, args: &[String]) -> String {
    std::iter::once(
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
    )
    .chain(args.iter().cloned())
    .map(|a| quote_arg(&a))
    .collect::<Vec<_>>()
    .join(" ")
}

fn drive<T: CliBoard + SemihostBoard + 'static>(
    mut board: T,
    data: &[u8],
    cmdline: &str,
    timeout: Option<Limit>,
    rtt: RttMode,
    verbose: bool,
    fault_policy: Option<FaultPolicyArg>,
    mmio: Option<MmioPolicyArg>,
    op_limits: Option<OpLimitPolicyArg>,
    board_name: Board,
) -> Result<Outcome, String> {
    let loaded = board.load_elf(data)?;
    // probe-rs stops a test on HardFault (vector catch); halting before
    // delivery gives the same fast status-101 failure for panic-probe's UDF
    // instead of spinning in cortex-m-rt's HardFault loop until the timeout.
    let policy = fault_policy.or_else(|| {
        matches!(
            board_name,
            Board::Pico2 | Board::XiaoRp2350 | Board::Pico | Board::XiaoRp2040
        )
        .then_some(FaultPolicyArg::Halt)
    });
    if let Some(policy) = policy {
        board
            .set_fault_policy(policy.into())
            .map_err(|e| format!("--fault-policy: {e}"))?;
    }
    if let Some(policy) = mmio {
        board
            .set_mmio_policy(policy.into())
            .map_err(|e| format!("--mmio: {e}"))?;
    }
    let warnings = crate::run::WarningPrinter::default();
    if let Some(policy) = op_limits {
        board
            .set_op_limit_policy(policy.into())
            .map_err(|e| format!("--op-limits: {e}"))?;
    }
    if verbose {
        eprintln!("ELF loaded: entry=0x{:08x}", loaded.entry_point);
    }
    let hz = board.sys_clk_hz();
    // Only fixed-clock RP boards implement SemihostBoard.
    let clock = Timeline::new(0, hz);
    let limit = Tick(timeout.unwrap_or(Limit::TEN_SECONDS).due(&clock));
    let mut host = Semihost::new(cmdline, hz, 0);
    let range = board.rtt_capability().map(|cap| cap.scan_range);
    let enabled = match rtt {
        RttMode::Off => false,
        RttMode::On => true,
        RttMode::Auto => RttReader::find_rtt_symbol(data).is_some() && range.is_some(),
    };
    if enabled && range.is_none() {
        return Err("RTT is not supported on this board".into());
    }
    let mut reader = if enabled {
        let range = range.unwrap();
        Some(RttReader::new(data, range.sram_base, range.sram_size))
    } else {
        None
    };
    // 1 ms bounds a continuously written 1 KiB RTT ring to practical log rates.
    let interval = (hz / 1000).max(1);
    let (status, exited, halted) = loop {
        let next = Tick(board.current_tick().0.saturating_add(interval).min(limit.0));
        let stop = run_semihosting_until(&mut board, &mut host, next);
        let out = host.take_stdout();
        if !out.is_empty() {
            let written = io::stdout().write_all(&out).map_err(|e| e.to_string());
            warnings.on_error(&board, written)?;
            let flushed = io::stdout().flush().map_err(|e| e.to_string());
            warnings.on_error(&board, flushed)?;
        }
        let written = io::stderr()
            .write_all(&host.take_stderr())
            .map_err(|e| e.to_string());
        warnings.on_error(&board, written)?;
        for message in host.take_warnings() {
            eprintln!("warning: semihosting: {message}");
        }
        if let Some(reader) = &mut reader
            && let Some(cap) = board.rtt_capability()
        {
            reader.poll(cap.memory);
        }
        match stop {
            SemihostStop::Call(_) => continue,
            SemihostStop::Limit if board.current_tick() < limit => continue,
            SemihostStop::Exit(exit) => {
                let (code, diagnostic) = exit.status();
                if let Some(text) = diagnostic {
                    eprintln!("{text}");
                }
                break (code, true, false);
            }
            SemihostStop::Halted => {
                let reason = board.halt_reason().unwrap_or("no progress");
                eprintln!("HALTED: {reason}");
                if matches!(board_name, Board::Pico | Board::XiaoRp2040)
                    && reason.contains("UndefinedInstruction")
                {
                    eprintln!(
                        "hint: if this ELF targets thumbv8m (RP2350), pass --board pico2 or xiao-rp2350"
                    );
                }
                if let Some(lockup) = board.lockup_report() {
                    eprintln!("{lockup}");
                }
                break (101, false, true);
            }
            SemihostStop::Limit => {
                eprintln!(
                    "TIMEOUT: virtual time limit reached after {}; raise it with --timeout 15s",
                    position(
                        clock.time_at(board.current_tick().0),
                        board.current_tick().0
                    )
                );
                break (124, false, false);
            }
        }
    };
    warnings.print(&board);
    let uart = board.drain_uart_tx(0);
    io::stdout().write_all(&uart).map_err(|e| e.to_string())?;
    io::stdout().flush().map_err(|e| e.to_string())?;
    Ok(Outcome {
        board: Box::new(board),
        status,
        exited,
        halted,
        uart,
    })
}

fn execute(
    board: Board,
    st_link_mco: Option<StLinkMco>,
    variant: &VariantArgs,
    path: &Path,
    args: &[String],
    timeout: Option<Limit>,
    rtt: RttMode,
    verbose: bool,
    circuit: Option<&Path>,
    fault_policy: Option<FaultPolicyArg>,
    mmio: Option<MmioPolicyArg>,
    op_limits: Option<OpLimitPolicyArg>,
) -> Result<Outcome, String> {
    board.mco_enabled(st_link_mco)?;
    let resolved = errata_cmd::resolve(board, variant)?;
    if verbose && let Some((config, set)) = &resolved {
        errata_cmd::print_active(board, config, *set);
    }
    if matches!(
        board,
        Board::ArduinoUno
            | Board::NucleoF411re
            | Board::NucleoF446re
            | Board::NucleoH743zi2
            | Board::NucleoH753zi
            | Board::NucleoG071rb
            | Board::Nrf52840Dk
            | Board::XiaoNrf52840
            | Board::NucleoL476rg
            | Board::XiaoCh32x035
            | Board::BluePill
    ) {
        return Err("semihosting is not supported on this board".into());
    }
    let data = std::fs::read(path).map_err(|e| {
        format!(
            "failed to read {}: {e} (expected ELF firmware, or a project containing mimop.toml for run and check)",
            path.display()
        )
    })?;
    if !data.starts_with(b"\x7fELF") {
        return Err("semihosting requires an ELF firmware file".into());
    }
    let line = cmdline(path, args);
    let board_name = board;
    macro_rules! board {
        ($ty:ty) => {{
            let mut board = <$ty>::with_errata(resolved.as_ref().unwrap().0.clone())
                .map_err(|e| e.to_string())?;
            if let Some(path) = circuit {
                let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
                let graph = serde_json::from_str(&json)
                    .map_err(|e| format!("invalid circuit JSON: {e}"))?;
                CliBoard::load_circuit(&mut board, &graph)?;
            }
            drive(
                board,
                &data,
                &line,
                timeout,
                rtt,
                verbose,
                fault_policy,
                mmio,
                op_limits,
                board_name,
            )
        }};
    }
    match board {
        Board::Pico => board!(mimop_rp_pico::PicoSystem),
        Board::Pico2 => board!(mimop_rp_pico2::Pico2System),
        Board::XiaoRp2040 => board!(mimop_xiao_rp2040::XiaoRp2040System),
        Board::XiaoRp2350 => board!(mimop_xiao_rp2350::XiaoRp2350System),
        Board::ArduinoUno
        | Board::NucleoF411re
        | Board::NucleoF446re
        | Board::NucleoH743zi2
        | Board::NucleoH753zi
        | Board::NucleoG071rb
        | Board::Nrf52840Dk
        | Board::XiaoNrf52840
        | Board::NucleoL476rg
        | Board::XiaoCh32x035
        | Board::BluePill => {
            unreachable!()
        }
    }
}

// `--st-link-mco` and `--op-limits` are not offered here: both only act on
// Nucleo/Blue Pill boards, which have no semihosting support.
pub fn cmd_test_runner(args: &TestRunnerArgs) -> i32 {
    match execute(
        args.board,
        None,
        &args.variant,
        Path::new(&args.firmware_and_args[0]),
        &args.firmware_and_args[1..],
        args.timeout,
        args.rtt,
        args.verbose,
        None,
        args.fault_policy,
        args.mmio,
        None,
    ) {
        Ok(out) => out.status,
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

fn validate_run(args: &RunArgs) -> Result<(), String> {
    let mut bad = args.ethernet.flags();
    if !args.component.is_empty() {
        bad.push("--component / fixture component");
    }
    if args.gdb.is_some() {
        bad.push("--gdb");
    }
    if args.bmp.is_some() {
        bad.push("--bmp");
    }
    if args.steps.is_some() {
        bad.push("--steps");
    }
    if args.trace {
        bad.push("--trace");
    }
    if args.trace_regs {
        bad.push("--trace-regs");
    }
    if args.vcd.is_some() {
        bad.push("--vcd");
    }
    if args.vcd_signals.is_some() {
        bad.push("--vcd-signals");
    }
    if !args.input.is_empty() {
        bad.push("--input");
    }
    if !args.stimulus.is_empty() {
        bad.push("--stimulus");
    }
    if !args.stimulus_map.is_empty() {
        bad.push("--stimulus-map");
    }
    if args.record_input.is_some() {
        bad.push("--record-input");
    }
    if !args.press_button.is_empty() {
        bad.push("--press-button");
    }
    if args.gpio_in.is_some() {
        bad.push("--gpio-in");
    }
    if args.load_addr.is_some() {
        bad.push("--load-addr");
    }
    if args.entry_point.is_some() {
        bad.push("--entry-point");
    }
    if args.initial_sp.is_some() {
        bad.push("--initial-sp");
    }
    if args.profile {
        bad.push("--profile");
    }
    #[cfg(feature = "scenario")]
    {
        if args.scenario.is_some() {
            bad.push("--scenario");
        }
        if args.scenario_report.is_some() {
            bad.push("--scenario-report");
        }
        if args.seed.unwrap_or_default() != 0 {
            bad.push("--seed");
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "--semihosting cannot be combined with {}",
            bad.join(", ")
        ))
    }
}

pub(crate) fn execute_run(args: &RunArgs) -> Result<Outcome, String> {
    validate_run(args)?;
    execute(
        args.board.unwrap_or(Board::Pico),
        args.st_link_mco,
        &args.variant,
        args.firmware
            .as_deref()
            .ok_or("firmware file is required")?,
        &[],
        args.timeout,
        if args.rtt { RttMode::On } else { RttMode::Off },
        args.verbose,
        args.circuit.as_deref(),
        args.fault_policy,
        args.mmio,
        args.op_limits,
    )
}

pub fn cmd_run(args: &RunArgs) -> i32 {
    match execute_run(args) {
        Ok(out) => out.status,
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cmdline_quoting() {
        assert_eq!(
            cmdline(
                Path::new("/tmp/fw.elf"),
                &["foo".into(), "a b".into(), "a\"b".into()]
            ),
            "fw.elf foo \"a b\" \"a\\\"b\""
        );
    }
    #[test]
    fn exit_mapping() {
        use mimop_core::semihosting::ExitRequest;
        assert_eq!(
            ExitRequest {
                reason: 0x20026,
                subcode: Some(0)
            }
            .status()
            .0,
            0
        );
        assert_eq!(
            ExitRequest {
                reason: 0x20026,
                subcode: Some(42)
            }
            .status()
            .0,
            42
        );
        assert_eq!(
            ExitRequest {
                reason: 0x20023,
                subcode: None
            }
            .status()
            .0,
            1
        );
    }
}

#[cfg(test)]
mod parser_tests {
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: Command,
    }
    #[derive(clap::Subcommand)]
    enum Command {
        TestRunner(TestRunnerArgs),
    }
    #[test]
    fn arguments_after_elf_are_raw() {
        let parsed = Cli::try_parse_from([
            "mimop",
            "test-runner",
            "x.elf",
            "--help",
            "--timeout",
            "1",
            "--verbose",
        ])
        .unwrap();
        let Command::TestRunner(args) = parsed.command;
        assert_eq!(
            args.firmware_and_args,
            ["x.elf", "--help", "--timeout", "1", "--verbose"]
        );
        let parsed =
            Cli::try_parse_from(["mimop", "test-runner", "--timeout", "0tick", "x.elf"]).unwrap();
        let Command::TestRunner(args) = parsed.command;
        assert_eq!(args.timeout, Some(Limit::Tick(0)));
    }
}
