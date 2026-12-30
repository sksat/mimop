//! Cortex-M cores share instruction execution and exception handling across SoCs.
//! Cortex-M33 (Armv8-M Mainline) extends the Armv7-M implementation.
//! The fused-loop entry lives in `mainline::fused`; each SoC keeps its tick,
//! bus, and `run_*` loops in its own crate.

pub mod mainline;
pub mod v6m;

/// Locate the exception frame written by an observed Cortex-M step.
pub mod observe_frame;
pub mod pmsa;

pub mod debug;
