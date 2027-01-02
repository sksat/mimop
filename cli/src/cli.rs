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

use mimop::errata::{ChipVariant, ErrataRegistry, ResolvedErrata};
#[derive(Clone, Copy)]
pub struct BoardVariants {
    pub registry: &'static ErrataRegistry,
    pub default: ChipVariant,
    pub packages: &'static [&'static str],
    pub make: fn(ResolvedErrata) -> Result<Box<dyn run::CliBoard>, String>,
}
pub(crate) fn variants(name: &str) -> Option<BoardVariants> {
    RUNNER.get()?.boards.get(name)?.variants
}
pub(crate) mod definition;
mod view;
fn factory(id: &str) -> Option<&'static Factory> {
    if let Some((_, factory)) = definition::find(id) {
        return Some(factory);
    }
    RUNNER.get()?.boards.get(id).map(AsRef::as_ref)
}
pub(crate) fn state_board(state_id: &str) -> Option<&'static str> {
    if let Some((c, _)) = definition::installed()
        .into_iter()
        .find(|(c, _)| c.state_id == state_id)
    {
        return Some(c.id);
    }
    RUNNER
        .get()?
        .boards
        .get_key_value(state_id)
        .map(|(&id, _)| id)
}
pub(crate) fn board_view(id: &str) -> Option<&'static mimop::board_view::BoardView> {
    factory(id)?.view.as_ref()
}
struct Factory {
    view: Option<mimop::board_view::BoardView>,
    variants: Option<BoardVariants>,
    cli: Box<dyn Fn() -> Box<dyn run::CliBoard> + Send + Sync>,
    web: Box<dyn Fn() -> Box<dyn WebBoard> + Send + Sync>,
}
#[derive(Default)]
pub struct Cli {
    last: Option<&'static str>,
    boards: BTreeMap<&'static str, Arc<Factory>>,
}

// Only the process entry point installs a registry. Library sessions remain independent.
static RUNNER: OnceLock<Cli> = OnceLock::new();
pub(crate) fn registered_ids() -> Vec<&'static str> {
    RUNNER
        .get()
        .into_iter()
        .flat_map(|cli| cli.boards.keys().copied())
        .chain(definition::installed().into_iter().map(|(c, _)| c.id))
        .collect()
}
pub(crate) fn registered(name: &str) -> Option<&'static str> {
    if let Some((c, _)) = definition::find(name) {
        return Some(c.id);
    }
    RUNNER.get()?.boards.get_key_value(name).map(|(&id, _)| id)
}
pub(crate) fn create(name: &str) -> Box<dyn run::CliBoard> {
    (factory(name).unwrap().cli)()
}
pub(crate) fn web_board(name: &str) -> Option<Box<dyn WebBoard>> {
    Some((factory(name)?.web)())
}

impl Cli {
    pub fn new() -> Self {
        Self::default()
    }
    /// Register a fresh board constructor under its saved-state ID.
    pub fn board<B: run::CliBoard + WebBoard + 'static>(
        mut self,
        name: &'static str,
        make: fn() -> B,
    ) -> Self {
        assert!(
            !name.is_empty() && run::parse_board(name).is_err() && !self.boards.contains_key(name),
            "invalid or duplicate board name: {name}"
        );
        self.last = Some(name);
        self.boards.insert(
            name,
            Arc::new(Factory {
                view: None,
                variants: None,
                cli: Box::new(move || Box::new(make())),
                web: Box::new(move || Box::new(make())),
            }),
        );
        self
    }
    /// Attach a TOML drawing to the most recently registered board.
    pub fn view(mut self, source: &str) -> Self {
        let id = self.last.expect("view requires a board");
        let factory = Arc::get_mut(self.boards.get_mut(id).unwrap()).unwrap();
        assert!(factory.view.is_none(), "duplicate view for {id}");
        factory.view = Some(
            view::parse_view(source, (factory.web)().as_ref())
                .unwrap_or_else(|error| panic!("{id} view: {error}")),
        );
        self
    }
    /// Register the board's variant-aware CLI constructor alongside its default constructor.
    pub fn board_with_variants<B: run::CliBoard + WebBoard + 'static>(
        self,
        name: &'static str,
        make: fn() -> B,
        variants: BoardVariants,
    ) -> Self {
        let mut cli = self.board(name, make);
        Arc::get_mut(cli.boards.get_mut(name).unwrap())
            .unwrap()
            .variants = Some(variants);
        cli
    }
    /// Start a session with a registered or built-in board, without running the CLI.
    pub fn emulator(&self, name: &str) -> Result<Emulator<dyn mimop::SessionBoard>, BuildError> {
        let mut registry = crate::board_registry();
        if name.ends_with(".toml") {
            let (config, factory) =
                definition::read(name.as_ref()).map_err(BuildError::Configuration)?;
            registry.register_boxed(config.id, move || Ok((factory.web)()));
            return registry.create(config.id);
        }
        for (&id, factory) in &self.boards {
            let factory = factory.clone();
            registry.register_boxed(id, move || Ok((factory.web)()));
        }
        registry.create(name)
    }
    /// Parse process arguments and exit with the selected command’s status.
    pub fn run(self) -> ! {
        assert!(RUNNER.set(self).is_ok());
        dispatch()
    }
}

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

#[cfg(feature = "license-notice")]
#[allow(
    semicolon_in_expressions_from_non_local_macros,
    reason = "notalawyer 0.3.0 ends include_notice! with a semicolon"
)]
pub(crate) const LICENSE_NOTICE: &str = notalawyer::include_notice!();

#[derive(Parser)]
#[cfg_attr(
    feature = "license-notice",
    command(args_conflicts_with_subcommands = true)
)]
#[cfg_attr(not(feature = "license-notice"), command(subcommand_required = true))]
#[command(
    name = "mimop",
    arg_required_else_help = true,
    version,
    after_help = "Documentation: https://mimop.dev/docs/ (for AI agents: https://mimop.dev/llms.txt)",
    about = "Deterministic microcontroller emulator CLI (RP2040, RP2350, ATmega328P, STM32F103, STM32F411, STM32F446, STM32G071, STM32L476, STM32H743, STM32H753, CH32X035, nRF52840)"
)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    pub(crate) command: Option<Commands>,
    /// Print third-party licenses
    #[cfg(feature = "license-notice")]
    #[arg(long)]
    license_notice: bool,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Run a multiboard CAN scenario and print JSON wire events
    Can {
        scenario: std::path::PathBuf,
        #[arg(long)]
        vcd: Option<std::path::PathBuf>,
    },
    /// Open the web workbench with a native emulator
    Serve(web::native::Args),
    /// Run firmware and display UART output
    Run(run::RunArgs),
    /// Run firmware and check expected values
    Check(check::CheckArgs),
    /// List silicon errata for a board variant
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
    let matches = Arguments::command().get_matches();
    let cli = Arguments::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    #[cfg(feature = "license-notice")]
    if cli.license_notice {
        use std::io::{self, Write};
        if let Err(error) = io::stdout().lock().write_all(LICENSE_NOTICE.as_bytes())
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            eprintln!("error: {error}");
            process::exit(1);
        }
        process::exit(0);
    }
    let mut command = cli.command.expect("clap requires a subcommand");
    let resolved = match &mut command {
        Commands::Run(args) => project::resolve(args),
        Commands::Check(args) => project::resolve(&mut args.run_args),
        _ => Ok(()),
    };
    if let Err(error) = resolved {
        eprintln!("error: {error}");
        process::exit(2);
    }
    if let Commands::Run(run::RunArgs {
        network: Some(n), ..
    })
    | Commands::Check(check::CheckArgs {
        run_args: run::RunArgs {
            network: Some(n), ..
        },
        ..
    }) = &command
    {
        process::exit(crate::network_cmd::run(n, matches.subcommand().unwrap()));
    }

    let exit_code = match command {
        Commands::Can { scenario, vcd } => {
            match crate::web_json::can::command(&scenario, vcd.as_deref()) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{e}");
                    2
                }
            }
        }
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

pub use crate::run::{CliBoard, Endpoint, RunArgs, RunResult};
pub use crate::{limit::Limit, run::ComponentInfo};
