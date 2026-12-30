//! mimop emulates microcontroller boards so Rust programs can run and test firmware.
//!
//! Add `mimop` and `mimop-pico` to your dependencies.
//!
//! This Pico example
//! waits for the firmware in [examples/library](https://github.com/sksat/mimop/tree/main/examples/library)
//! to print `ready`, presses the switch on GP2 and checks the LED.
//!
//! ```rust
//! use mimop::{Emulator, scenario::uart};
//! use std::time::Duration;
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//! #    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/library");
//! #    if !dir.is_dir() || std::process::Command::new("arm-none-eabi-gcc").arg("--version").output().is_err() { return Ok(()); }
//! #    assert!(std::process::Command::new("sh").arg(dir.join("build.sh")).status()?.success());
//! #    std::env::set_current_dir(dir)?;
//!     let mut emu = Emulator::new(mimop_pico::Pico::new)?;
//!     emu.load_firmware(&std::fs::read("s1.elf")?)?;
//!     emu.run(|s| async move {
//!         s.wait(uart(0).line("ready"))
//!             .within(Duration::from_millis(10))
//!             .await?;
//!         s.gpio(2)?.set(true)?;
//!         s.wait(uart(0).line("pressed"))
//!             .within(Duration::from_millis(10))
//!             .await?;
//!         Ok(())
//!     })?;
//!     assert!(emu.led_on().unwrap());
//!     Ok(())
//! }
//! ```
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

pub use mimop_components as components;
pub use mimop_core::{self as core, board, board::Board, board_io};
pub use mimop_record as record;
pub use mimop_scenario as scenario;
pub mod controls;
#[path = "manifest.rs"]
pub mod project;

mod emulator;
pub use emulator::{BoardRegistry, SessionBoard};
pub use emulator::{BuildError, Emulator, LoadError, RecordError, RunError, StateError};
pub use mimop_core::{board_io::InputError, time::Tick};
pub use mimop_record::signal::SignalKind as Signal;
pub use mimop_scenario::report::ScenarioOutcome as RunReport;
pub use project::ProjectError;
