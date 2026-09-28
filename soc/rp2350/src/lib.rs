//! RP2350 SoC emulator.
//!
//! Dual-architecture SoC with per-core ARM Cortex-M33 / RISC-V Hazard3 selection.
//! See DESIGN.md §10.9 for architecture overview.

pub mod cpu;
pub mod exclusive;
pub mod hstx;
pub mod isa_spec;
pub mod multicore;
pub mod nvic;
pub mod scs;
pub mod sio;
pub mod snapshot;
pub mod sysexc;
pub mod system;
pub mod systick;
pub mod timer;
pub mod uart;
