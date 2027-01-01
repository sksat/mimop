//! RP2350 SoC emulator.
//!
//! The RP2350 is a dual-architecture SoC whose cores can each boot as an
//! ARM Cortex-M33 or a RISC-V Hazard3. Direct ELF loading supports
//! single-core Hazard3 execution from SRAM and XIP.
//! See DESIGN.md §10.9 for the architecture overview.

pub mod bootrom;
// CPU docs are deferred while these modules move into a shared Cortex-M crate;
// remove this allow when their doc comments are fixed.
#[allow(
    rustdoc::broken_intra_doc_links,
    rustdoc::invalid_html_tags,
    rustdoc::private_intra_doc_links
)]
pub mod cpu;
pub mod errata;
pub mod exclusive;
mod flash_elf;
pub mod hstx;
pub mod image_def;
mod itm;
pub mod leniency;
#[doc(hidden)]
pub mod lenient_reset_values;
pub mod mpu;
pub mod multicore;
pub mod nvic;
pub mod qmi;
pub mod scs;
pub mod security;
pub mod silicon_map;
pub mod sio;
pub mod snapshot;
pub mod state;
pub mod sysctrl;
pub mod sysexc;
pub mod system;
pub mod systick;
pub mod timer;
pub mod tmds;
pub mod uart;

pub mod semihosting;

pub mod board;
pub use board::{Board, Wiring};
