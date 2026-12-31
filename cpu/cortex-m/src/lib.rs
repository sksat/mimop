//! Cortex-M CPU cores for Armv6-M and Armv7-M.
//! Cortex-M33 (Armv8-M Mainline) extends [`v7m`] with a separate profile.
//! The fused-loop entry lives in `v7m::fused`; each SoC keeps its tick,
//! bus, and `run_*` loops in its own crate.

pub mod v6m;
pub mod v7m;

/// Locate the exception frame written by an observed Cortex-M step.
pub mod observe_frame;
pub mod pmsa;

pub mod bmp;
pub mod debug;
