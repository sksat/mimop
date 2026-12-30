mod assert_cmd;
mod check;
mod errata_cmd;
mod ethernet_cmd;
mod faults_cmd;
mod interrupt;
mod limit;
mod live;
mod output;
mod pace;
mod png;
mod project;
mod rtt_reader;
mod run;
#[cfg(feature = "scenario")]
mod scenario_cmd;
mod semihost_cmd;
mod serial_link;
mod web;

use std::process;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "mimop",
    version,
    about = "Deterministic microcontroller emulator CLI (RP2040, RP2350, ATmega328P, STM32F103, STM32F411, STM32F446, STM32G071, STM32L476, STM32H743, STM32H753, xiao-ch32x035)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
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

fn main() {
    let mut cli = Cli::parse();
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
