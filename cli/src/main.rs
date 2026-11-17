mod assert_cmd;
mod check;
mod output;
mod run;

use std::process;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "essiun",
    version,
    about = "Deterministic microcontroller emulator CLI (RP2040, RP2350, ATmega328P)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run firmware and display UART output
    Run(run::RunArgs),
    /// Run firmware and check expected values
    Check(check::CheckArgs),
}

fn main() {
    let cli = Cli::parse();

    let exit_code = match cli.command {
        Commands::Run(args) => run::cmd_run(&args),
        Commands::Check(args) => check::cmd_check(&args),
    };

    process::exit(exit_code);
}
