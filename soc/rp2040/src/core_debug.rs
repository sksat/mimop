//! RP2040 CoreSight debug register configuration.
//!
//! Re-exports ARM Cortex-M common definitions from mimop-core,
//! with RP2040-specific FPB comparator count (4, per Cortex-M0+ spec).

pub use mimop_core::arm::core_debug::*;

/// RP2040 FPB unit with 4 comparators (Cortex-M0+ maximum).
pub type Rp2040FpbUnit = mimop_core::arm::core_debug::FpbUnit<4>;
