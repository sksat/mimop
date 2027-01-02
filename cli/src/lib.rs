//! Command-line runner, built-in board registry and browser bridge.
use mimop::BuildError;
#[cfg(feature = "cli")]
use mimop::Emulator;
pub mod boards;
#[cfg(feature = "cli")]
mod chips;
pub mod web_json;
#[cfg(feature = "cli")]
pub use cli::Cli;
pub use web_json::board_registry;
#[cfg(feature = "cli")]
mod assert_cmd;
#[cfg(feature = "cli")]
mod check;
#[cfg(feature = "cli")]
pub mod cli;
#[cfg(feature = "cli")]
mod errata_cmd;
#[cfg(feature = "cli")]
mod ethernet_cmd;
#[cfg(feature = "cli")]
mod faults_cmd;
#[cfg(feature = "cli")]
mod interrupt;
#[cfg(feature = "cli")]
mod limit;
#[cfg(feature = "cli")]
mod live;
#[cfg(feature = "cli")]
mod network_cmd;
#[cfg(feature = "cli")]
mod output;
#[cfg(feature = "cli")]
mod pace;
#[cfg(feature = "cli")]
mod png;
#[cfg(feature = "cli")]
#[path = "project.rs"]
mod resolve_project;
#[cfg(feature = "cli")]
mod rtt_reader;
#[cfg(feature = "cli")]
mod run;
#[cfg(feature = "scenario")]
#[cfg(feature = "cli")]
mod scenario_cmd;
#[cfg(feature = "cli")]
mod semihost_cmd;
#[cfg(feature = "cli")]
mod serial_link;
#[cfg(feature = "cli")]
mod web;
