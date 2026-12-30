//! Build a command-line runner with additional board constructors.
#[cfg(feature = "scenario")]
use crate::scenario_cmd;
use crate::{
    BuildError, Emulator, check, errata_cmd, faults_cmd, resolve_project as project, run,
    semihost_cmd, web, web_json::WebBoard,
};
use std::{
    collections::BTreeMap,
    process,
    sync::{Arc, OnceLock},
};

struct Factory {
    cli: Box<dyn Fn() -> Box<dyn run::CliBoard> + Send + Sync>,
    web: Box<dyn Fn() -> Box<dyn WebBoard> + Send + Sync>,
}
#[derive(Default)]
pub struct Cli {
    boards: BTreeMap<&'static str, Arc<Factory>>,
}

// Only the process entry point installs a registry. Library sessions remain independent.
static RUNNER: OnceLock<Cli> = OnceLock::new();
pub(crate) fn registered(name: &str) -> Option<&'static str> {
    RUNNER.get()?.boards.get_key_value(name).map(|(&id, _)| id)
}
pub(crate) fn create(name: &str) -> Box<dyn run::CliBoard> {
    (RUNNER.get().unwrap().boards[name].cli)()
}
pub(crate) fn web_board(name: &str) -> Option<Box<dyn WebBoard>> {
    Some((RUNNER.get()?.boards.get(name)?.web)())
}

impl Cli {
    pub fn new() -> Self {
        Self::default()
    }
    /// Register a fresh board constructor under its saved-state ID.
    #[allow(private_bounds)]
    pub fn board<B: run::CliBoard + WebBoard + 'static>(
        mut self,
        name: &'static str,
        make: fn() -> B,
    ) -> Self {
        assert!(
            !name.is_empty() && run::parse_board(name).is_err() && !self.boards.contains_key(name),
            "invalid or duplicate board name: {name}"
        );
        self.boards.insert(
            name,
            Arc::new(Factory {
                cli: Box::new(move || Box::new(make())),
                web: Box::new(move || Box::new(make())),
            }),
        );
        self
    }
    /// Start a session with a registered or built-in board, without running the CLI.
    pub fn emulator(&self, name: &str) -> Result<Emulator, BuildError> {
        let Some(f) = self.boards.get(name).cloned() else {
            return Emulator::new(name);
        };
        Emulator::registered(name, move || (f.web)())
    }
    /// Parse process arguments and exit with the selected command’s status.
    pub fn run(self) -> ! {
        assert!(RUNNER.set(self).is_ok());
        dispatch()
    }
}

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "mimop",
    version,
    about = "Deterministic microcontroller emulator CLI (RP2040, RP2350, ATmega328P, STM32F103, STM32F411, STM32F446, STM32G071, STM32L476, STM32H743, STM32H753, xiao-ch32x035)"
)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Open the web workbench with a native emulator
    Serve(web::native::Args),
    /// Run firmware and display UART output
    Run(run::RunArgs),
    /// Run firmware and check expected values
    Check(check::CheckArgs),
    /// List RP silicon errata for a board variant
    Errata(errata_cmd::ErrataArgs),
    /// List host fault injection capabilities for a board
    Faults(faults_cmd::FaultsArgs),
    /// Run an ELF as a Cargo runner using Arm semihosting
    TestRunner(semihost_cmd::TestRunnerArgs),
    #[cfg(feature = "scenario")]
    /// Print TypeScript declarations for supported boards
    ScenarioTypes,
}

fn dispatch() -> ! {
    let mut cli = Arguments::parse();
    let resolved = match &mut cli.command {
        Commands::Run(args) => project::resolve(args),
        Commands::Check(args) => project::resolve(&mut args.run_args),
        _ => Ok(()),
    };
    if let Err(error) = resolved {
        eprintln!("error: {error}");
        process::exit(2);
    }

    let exit_code = match cli.command {
        Commands::Serve(args) => match web::native::serve(args) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("error: {e}");
                2
            }
        },
        Commands::Run(args) => run::cmd_run(&args),
        Commands::Check(args) => check::cmd_check(&args),
        Commands::Errata(args) => errata_cmd::cmd_errata(&args),
        Commands::Faults(args) => faults_cmd::cmd_faults(&args),
        Commands::TestRunner(args) => semihost_cmd::cmd_test_runner(&args),
        #[cfg(feature = "scenario")]
        Commands::ScenarioTypes => {
            print!("{}", scenario_cmd::types());
            0
        }
    };

    process::exit(exit_code);
}
