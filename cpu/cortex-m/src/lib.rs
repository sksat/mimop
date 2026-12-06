//! Shared ARMv6-M and ARMv7E-M / ARMv8-M Mainline Cortex-M CPU cores let
//! RP2040, RP2350, and STM32 SoCs implement the architecture once.
//! The fused-loop entry is defined here as `mainline_fused_entry!` and expanded
//! in each SoC crate; its tick, bus, and `run_*` loops stay in that crate.

pub mod mainline;
pub mod v6m;

// Macro expansions use this path to avoid requiring a fixed dependency name in SoC crates.
#[doc(hidden)]
pub use essiun_core as __core;
