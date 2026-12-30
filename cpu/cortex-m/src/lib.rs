//! Shared ARMv6-M and ARMv7E-M / ARMv8-M Mainline Cortex-M CPU cores let
//! RP2040, RP2350, and STM32 SoCs implement the architecture once.
//! The fused-loop entry lives in `mainline::fused`; each SoC keeps its tick,
//! bus, and `run_*` loops in its own crate.

pub mod mainline;
pub mod v6m;

/// Locate the exception frame written by an observed Cortex-M step.
pub mod observe_frame;
pub mod pmsa;

pub mod debug;
