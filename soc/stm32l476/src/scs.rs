//! Cortex-M4 r0p1 system control registers (DDI 0403E B3.2).
pub use mimop_cortex_m::v7m::scs::ScsFlags;

/// Implemented Cortex-M4F system control registers.
pub type Scs = mimop_cortex_m::v7m::scs::Scs<crate::chip::Stm32l476>;
