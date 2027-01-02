//! `mimop run` for a project with several boards or wires between pins.
use crate::{limit::Limit, run::RunArgs};
use clap::{ArgMatches, CommandFactory, parser::ValueSource};
use mimop::{
    network::{Delay, NetworkError},
    project::Wire,
};
use std::{io::Write, sync::atomic::Ordering, time::Duration};

#[derive(Clone)]
pub(crate) struct Network {
    /// The effective options of each board, by its ID.
    pub boards: Vec<(String, RunArgs)>,
    pub wires: Vec<Wire>,
    pub ethernet: Vec<(Vec<String>, Delay)>,
    pub timeout: Option<Limit>,
    pub verbose: bool,
}

const DEFAULT_TIME: Duration = Duration::from_millis(10);
/// Virtual time between two looks at the UARTs.
const SLICE: Duration = Duration::from_millis(1);
/// Options that hold for every board, or for the run as a whole.
const SHARED: [&str; 6] = [
    "firmware",
    "timeout",
    "verbose",
    "mmio",
    "op_limits",
    "fault_policy",
];

pub(crate) fn run(network: &Network, (command, given): (&str, &ArgMatches)) -> i32 {
    match execute(network, command, given) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("error: {error}");
            2
        }
    }
}

fn execute(args: &Network, command: &str, given: &ArgMatches) -> Result<i32, String> {
    check_options(command, given)?;
    let time = match args.timeout {
        None => DEFAULT_TIME,
        Some(Limit::Duration(atto)) => Duration::from_nanos(
            u64::try_from(atto.div_ceil(1_000_000_000)).map_err(|_| "--timeout is too long")?,
        ),
        Some(Limit::Tick(_)) => {
            return Err(
                "the boards have clocks of their own: give --timeout as a time, for example 200ms"
                    .into(),
            );
        }
    };
    let mut network = mimop::network::Network::new();
    let mut output = vec![];
    for (id, args) in &args.boards {
        let prepared = crate::run::prepare(args).map_err(|e| format!("{id}: {e}"))?;
        network
            .add_board(id, prepared.sys, prepared.components)
            .map_err(|e| e.to_string())?;
        if let Some(spec) = &args.usb_peer {
            let peer = crate::resolve_project::peer_input(spec)?;
            network
                .input(id, mimop::record::input::Action::Usb(peer))
                .map_err(|e| e.to_string())?;
        }
        output.push(Output { id, line: vec![] });
    }
    for wire in &args.wires {
        let pins: Vec<_> = wire.iter().map(|(b, p)| (b.as_str(), p.as_str())).collect();
        network.connect(&pins).map_err(|e| format!("wires: {e}"))?;
    }
    for (boards, delay) in &args.ethernet {
        let boards: Vec<_> = boards.iter().map(String::as_str).collect();
        network
            .connect_ethernet(&boards, delay.clone())
            .map_err(|e| format!("cables: {e}"))?;
    }
    let interrupt = crate::interrupt::install()?;
    let mut failure = None;
    let mut elapsed = Duration::ZERO;
    while elapsed < time && failure.is_none() {
        if interrupt.load(Ordering::Relaxed) {
            output.iter_mut().for_each(Output::end);
            eprintln!("error: interrupted at {:?}", network.time());
            return Ok(crate::interrupt::EXIT_CODE);
        }
        let slice = SLICE.min(time - elapsed);
        failure = network.run_for(slice).err();
        elapsed += slice;
        for conflict in network.take_conflicts() {
            eprintln!(
                "warning: two outputs drive {} to different levels at {:?}",
                conflict.pins.join(" and "),
                conflict.at
            );
        }
        for board in &mut output {
            board.print(
                &network
                    .take_uart_tx(board.id, 0)
                    .map_err(|e| e.to_string())?,
            );
        }
    }
    output.iter_mut().for_each(Output::end);
    for id in network.boards() {
        let board = network.board(id).map_err(|e| e.to_string())?;
        for warning in board
            .lenient_mmio_warnings()
            .iter()
            .chain(&board.op_limit_warnings())
        {
            eprintln!("warning: {id}: {warning}");
        }
    }
    if args.verbose {
        for id in network.boards() {
            let board = network.board(id).map_err(|e| e.to_string())?;
            eprintln!("{id}: {}", board.debug_summary());
        }
        eprintln!("Elapsed: {:?}", network.time());
    }
    match failure {
        None => Ok(0),
        Some(NetworkError::Run { board, source }) => {
            eprintln!("HALTED: {board}: {source}");
            Ok(1)
        }
        Some(error) => Err(error.to_string()),
    }
}

fn check_options(command: &str, given: &ArgMatches) -> Result<(), String> {
    if command != "run" {
        return Err(format!(
            "mimop {command} needs a project with one board and no [[wires]]"
        ));
    }
    let arguments = crate::cli::Arguments::command();
    let arguments = arguments.find_subcommand(command).expect("parsed command");
    for arg in arguments.get_arguments() {
        let id = arg.get_id().as_str();
        if !SHARED.contains(&id) && given.value_source(id) == Some(ValueSource::CommandLine) {
            return Err(format!(
                "--{} is not for projects with several boards or [[wires]]",
                arg.get_long().unwrap_or(id)
            ));
        }
    }
    Ok(())
}

/// Prints the UART of a board, each line with the ID of the board.
struct Output<'a> {
    id: &'a str,
    line: Vec<u8>,
}
impl Output<'_> {
    fn print(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte == b'\n' {
                self.end_line();
            } else {
                self.line.push(byte);
            }
        }
    }
    fn end(&mut self) {
        if !self.line.is_empty() {
            self.end_line();
        }
    }
    fn end_line(&mut self) {
        let line = String::from_utf8_lossy(&self.line);
        let line = line.strip_suffix('\r').unwrap_or(&line);
        // A reader that has gone away ends the output, not the run.
        let _ = writeln!(std::io::stdout(), "{}: {line}", self.id);
        self.line.clear();
    }
}
