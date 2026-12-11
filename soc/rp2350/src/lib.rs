//! RP2350 SoC emulator.
//!
//! The RP2350 is a dual-architecture SoC whose cores can each boot as an
//! ARM Cortex-M33 or a RISC-V Hazard3. This crate emulates the ARM
//! configuration (two Cortex-M33 cores). The Hazard3 RISC-V core is **not
//! implemented yet**: selecting `Arch::RiscV` for a core only installs a
//! placeholder that executes nothing (DESIGN.md §14.4, phases R-1.5 / R-3).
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
pub mod isa_spec;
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
pub mod uart;

pub mod semihosting;
