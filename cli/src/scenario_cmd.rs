use mimop::record::session::{Session, SessionReport};
use mimop::record::signal;
use mimop::scenario::report::ScenarioOutcome;
use mimop::scenario::runner::{RunConfig, Runner};
use mimop_scenario_ts::dts::{self, BoardTypeInfo};
use mimop_scenario_ts::ts;

use crate::run::{self, Board, CliBoard, RunArgs};

pub fn types() -> String {
    let boards = [
        ("pico", Board::Pico),
        ("xiao-rp2040", Board::XiaoRp2040),
        ("pico2", Board::Pico2),
        ("xiao-rp2350", Board::XiaoRp2350),
        ("arduino-uno", Board::ArduinoUno),
        ("nucleo-f411re", Board::NucleoF411re),
        ("nucleo-f446re", Board::NucleoF446re),
        ("nucleo-h743zi2", Board::NucleoH743zi2),
        ("nucleo-h753zi", Board::NucleoH753zi),
        ("nucleo-g071rb", Board::NucleoG071rb),
        ("nucleo-l476rg", Board::NucleoL476rg),
        ("xiao-ch32x035", Board::XiaoCh32x035),
        ("nrf52840-dk", Board::Nrf52840Dk),
        ("xiao-nrf52840", Board::XiaoNrf52840),
        ("blue-pill", Board::BluePill),
    ];
    dts::generate(&boards.map(|(name, kind)| {
        let board =
            run::create_board(kind, None, &crate::errata_cmd::VariantArgs::default()).unwrap();
        BoardTypeInfo::from_board(name, board.as_ref())
    }))
}

pub fn validate(args: &RunArgs) -> Result<(), String> {
    if args.scenario.is_none() {
        if args.scenario_report.is_some() {
            return Err("--scenario-report requires --scenario".into());
        }
        return Ok(());
    }
    for (bad, present) in [
        ("--input", !args.input.is_empty()),
        (
            "--stimulus",
            !args.stimulus.is_empty() || !args.stimulus_map.is_empty(),
        ),
        ("--steps", args.steps.is_some()),
        ("--trace", args.trace),
        ("--trace-regs", args.trace_regs),
        ("--gdb", args.gdb.is_some()),
        ("--bmp", args.bmp.or(args.probe_port).is_some()),
        ("--rtt", args.rtt),
    ] {
        if present {
            return Err(format!("--scenario cannot be combined with {bad}"));
        }
    }
    Ok(())
}

pub fn source(
    args: &RunArgs,
    components: &mut Vec<mimop::components::component::ComponentSpec>,
) -> Result<Option<ts::CompiledScript>, String> {
    let Some(path) = &args.scenario else {
        return Ok(None);
    };
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let compiled = ts::compile(&source, &path.to_string_lossy()).map_err(|error| {
        error
            .diagnostics
            .iter()
            .map(|d| format!("{}:{}:{}: {}", path.display(), d.line, d.column, d.message))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    for spec in &compiled.components {
        components.push(
            spec.parse()
                .map_err(|e| format!("{}: component {spec:?}: {e}", path.display()))?,
        );
    }
    Ok(Some(compiled))
}

pub fn drive<'a>(
    args: &RunArgs,
    board: &'a mut dyn CliBoard,
    session: Session<'a>,
    compiled: ts::CompiledScript,
) -> Result<(SessionReport, ScenarioOutcome), String> {
    let recording = if let Some(path) = &args.vcd {
        let gpio_count = board.gpio_output_state().pin_count;
        let port_mask = board.input_capabilities().paced_uart_ports;
        let ports = (8 - port_mask.leading_zeros()) as u8;
        let selected = signal::select(args.vcd_signals.as_deref(), gpio_count, ports)?;
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Some((file, selected))
    } else {
        None
    };
    let mut runner = Runner::with_session(
        board,
        session,
        RunConfig {
            seed: args.seed.unwrap_or_default(),
            limit_ticks: match args.timeout {
                Some(crate::limit::Limit::Tick(t)) => Some(t),
                _ => None,
            },
        },
    );
    let outcome = ts::run_compiled_with_runner(&mut runner, compiled, |session, board| {
        if let Some((file, selected)) = recording {
            session.start_recording(board, std::io::BufWriter::new(file), selected)?;
        }
        Ok(())
    });
    for (tick, message) in &outcome.log {
        let time = mimop::scenario::time::format_tick(*tick, outcome.sys_clk_hz);
        for line in message.split('\n') {
            eprintln!("[{time}] {line}");
        }
    }
    eprintln!("{outcome}");
    if let Some(path) = &args.scenario_report {
        let json = serde_json::to_string_pretty(&outcome).map_err(|e| e.to_string())?;
        std::fs::write(path, format!("{json}\n"))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let report = runner.finish()?;
    Ok((report, outcome))
}
