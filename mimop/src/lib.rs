//! mimop emulates microcontroller boards so Rust programs can run and test firmware.
//!
//! Add `mimop` and `mimop-pico` to your dependencies.
//!
//! ```no_run
//! use mimop::Emulator;
//! use std::time::Duration;
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut emu = Emulator::new(mimop_pico::Pico::new)?;
//!     emu.load_firmware(&std::fs::read("firmware.elf")?)?;
//!     emu.run_for(Duration::from_millis(10))?;
//!     println!("{:?}", emu.led_on());
//!     Ok(())
//! }
//! ```
//!
//! See [examples/library](https://github.com/sksat/mimop/tree/main/examples/library)
//! for an async scenario that presses a switch and checks the LED.
//!
//! [`Emulator::run_for`] advances virtual time, following firmware clock
//! changes. [`Emulator::run_until`] takes an absolute [`Tick`]. Both stop
//! at instruction boundaries. [`Emulator::run`] uses the same input queue
//! and clock for async Rust scenarios.
//!
//! # Building boards and components
//!
//! Implement [`Board`] and [`board_io::BoardInput`] for a board. For a custom
//! peripheral, start with [`components::spi_target::SpiTarget`] or
//! [`components::i2c_target::I2cTarget`].

pub mod air;
pub mod arm;
pub mod assert_dsl;
pub mod board;
pub mod board_io;
pub mod board_view;
pub mod bus;
pub mod bus_component;
pub mod can;
pub mod debug;
pub mod definition;
pub mod defmt_bridge;
pub mod derived_clock;
pub mod errata;
pub mod ethernet;
pub mod event;
pub mod exec_observe;
pub mod fault;
pub mod hex;
pub mod lenient_mmio;
pub mod network;
pub mod op_limits;
pub mod profile;
pub mod rtt;
pub mod rtt_poller;
pub mod scheduler;
pub mod state;
pub mod time;
pub mod trace;

pub mod semihosting;
pub mod uart_line;
pub mod usb;

pub mod components;
pub mod record;
pub mod scenario;
pub use board::Board;
pub mod controls;
#[path = "manifest.rs"]
pub mod project;

mod emulator;
pub use crate::record::signal::SignalKind as Signal;
pub use crate::scenario::report::ScenarioOutcome as RunReport;
pub use crate::{board_io::InputError, time::Tick};
pub use emulator::{BoardRegistry, SessionBoard};
pub use emulator::{BuildError, Emulator, LoadError, RecordError, RunError, StateError};
pub use project::ProjectError;
