//! RP2040 CoreSight debug register configuration.
//!
//! Re-exports ARM Cortex-M common definitions from essiun-core,
//! with RP2040-specific FPB comparator count (4, per Cortex-M0+ spec).

pub use essiun_core::arm::core_debug::*;

/// RP2040 FPB unit with 4 comparators (Cortex-M0+ maximum).
pub type Rp2040FpbUnit = essiun_core::arm::core_debug::FpbUnit<4>;
