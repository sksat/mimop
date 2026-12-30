//! Deterministic scenario execution for emulated boards.
//!
//! A boundary is the instant before an instruction. Startup inputs are applied,
//! then the baseline pads and UART cursors are sampled. After each single board
//! step, GPIO edges (pin order), UART bytes (port and byte order), completed UART
//! lines, then firmware Ethernet frames are observed. Monitors run before
//! waiters. Ready waiters resume in registration order. Script inputs are
//! applied in issue order after scheduled inputs, before the next instruction;
//! their effects are observed only at a later boundary. Deadlines are inclusive;
//! sleeps wake at the first boundary at or after their target. All time uses board ticks. UART regexes use Rust
//! regex syntax, without lookaround or backreferences. Named RNG streams are
//! independent and may be claimed once per run.
//! An absent `RunConfig::limit_ticks` selects ten virtual seconds. A completed
//! main task passes only after spawned tasks settle and monitor obligations
//! clear. Abandoned waits are warnings. UART sends report accepted bytes,
//! retries, and drops by request index; drops fail the run. The Rust async
//! facade uses deterministic polling driven solely by boundary progress.
//! `ScenarioRun` and `ts::TsRun` resume with a tick budget between complete
//! boundaries; dropping a run stops it without producing an outcome.

pub mod dts;
pub mod engine;
mod frames;
pub mod report;
pub mod rng;
pub mod runner;
pub mod rust_api;
pub mod time;
#[cfg(feature = "ts")]
pub mod ts;
pub use runner::{Progress, RunConfig, Runner, ScenarioRun};
pub use rust_api::{Scenario, gpio, run, uart};
