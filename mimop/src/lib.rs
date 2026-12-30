//! mimop emulates microcontroller boards so Rust programs can run and test firmware.
//!
//! # Example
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
//!     let mut emu = Emulator::new("pico")?;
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
//! # Features
//!
//! Both features are enabled by default. Set `default-features = false`
//! to use the library with Rust scenarios alone.
//!
//! - `cli` builds the command-line runner and enables coverage reporting.
//! - `scenario` enables TypeScript scenarios.
//!
//! # Modules
//!
//! | Module | Crate | Contents |
//! |---|---|---|
//! | [`project`] | `mimop` | project files and component wiring |
//! | [`components`] | `mimop-components` | external components and wiring |
//! | [`core`] | `mimop-core` | `Board as BoardTrait`, virtual time, bus traits, assert DSL |
//! | [`rp2040`] | `mimop-rp2040` | RP2040 SoC (Cortex-M0+ ×2, PIO, DMA, peripherals) |
//! | [`rp2350`] | `mimop-rp2350` | RP2350 SoC (Cortex-M33 ×2 with FPU/DSP and MPU, or Hazard3; PIO, DMA) |
//! | [`stm32f4`] | `mimop-stm32f4` | STM32F411 and STM32F446 SoCs (Cortex-M4F) |
//! | [`stm32h743`] | `mimop-stm32h743` | STM32H743/H753 SoC (Cortex-M7) |
//! | [`stm32g071`] | `mimop-stm32g071` | STM32G071 SoC (Cortex-M0+) |
//! | [`stm32l476`] | `mimop-stm32l476` | STM32L476 SoC (Cortex-M4F) |
//! | [`stm32f103`] | `mimop-stm32f103` | STM32F103 SoC (Cortex-M3) |
//! | [`atmega328p`] | `mimop-atmega328p` | ATmega328P SoC (AVR) |
//! | [`nrf52840`] | `mimop-nrf52840` | nRF52840 (Cortex-M4F) |
//! | [`ch32x035`] | `mimop-ch32x035` | CH32X035 (QingKe V4C) |
//! | [`scenario`] | `mimop-scenario` | async Rust scenarios and optional TypeScript |
//! | [`boards`] | `mimop-pico`, `mimop-pico2`, `mimop-xiao-rp2040`, `mimop-xiao-rp2350`, `mimop-arduino-uno`, `mimop-nucleo-f411re`, `mimop-nucleo-f446re`, `mimop-nucleo-g071rb`, `mimop-nucleo-l476rg`, `mimop-nucleo-h743zi2`, `mimop-nucleo-h753zi`, `mimop-blue-pill`, `mimop-nrf52840-dk`, `mimop-xiao-nrf52840`, `mimop-xiao-ch32x035` | board profiles |
//! | `coverage` (cli) | `mimop-coverage` | firmware coverage and virtual-time profiling |
//! | [`record`] | `mimop-record` | timed inputs, VCD and pcap recording and replay |

pub use mimop_atmega328p as atmega328p;
pub use mimop_ch32x035 as ch32x035;
pub use mimop_components as components;
pub use mimop_core as core;
#[cfg(feature = "cli")]
pub use mimop_coverage as coverage;
pub use mimop_nrf52840 as nrf52840;
pub use mimop_record as record;
pub use mimop_rp2040 as rp2040;
pub use mimop_rp2350 as rp2350;
pub use mimop_scenario as scenario;
pub use mimop_stm32f4 as stm32f4;
pub use mimop_stm32f103 as stm32f103;
pub use mimop_stm32g071 as stm32g071;
pub use mimop_stm32h743 as stm32h743;
pub use mimop_stm32l476 as stm32l476;

/// Board profiles: a SoC plus its fixed on-board wiring.
pub mod boards {
    pub use mimop_arduino_uno as arduino_uno;
    pub use mimop_blue_pill as blue_pill;
    pub use mimop_nrf52840_dk as nrf52840_dk;
    pub use mimop_nucleo_f411re as nucleo_f411re;
    pub use mimop_nucleo_f446re as nucleo_f446re;
    pub use mimop_nucleo_g071rb as nucleo_g071rb;
    pub use mimop_nucleo_h743zi2 as nucleo_h743zi2;
    pub use mimop_nucleo_h753zi as nucleo_h753zi;
    pub use mimop_nucleo_l476rg as nucleo_l476rg;
    pub use mimop_pico as pico;
    pub use mimop_pico2 as pico2;
    pub use mimop_xiao_ch32x035 as xiao_ch32x035;
    pub use mimop_xiao_nrf52840 as xiao_nrf52840;
    pub use mimop_xiao_rp2040 as xiao_rp2040;
    pub use mimop_xiao_rp2350 as xiao_rp2350;
}

#[path = "manifest.rs"]
pub mod project;
#[doc(hidden)]
pub mod web_json;

mod emulator;
use emulator::BuiltinBoard;
pub use emulator::{BuildError, Emulator, LoadError, RecordError, RunError, StateError};
pub use mimop_core::{board_io::InputError, time::Tick};
pub use mimop_record::signal::SignalKind as Signal;
pub use mimop_scenario::report::ScenarioOutcome as RunReport;
pub use project::ProjectError;
mod controls;

#[cfg(feature = "cli")]
extern crate self as mimop;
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
