//! Cortex-M4 r0p1 system control registers (DDI 0403E B3.2).
pub use mimop_cortex_m::mainline::scs::ScsFlags;

/// Implemented Cortex-M4F system control registers.
pub type Scs = mimop_cortex_m::mainline::scs::Scs<crate::chip::Stm32l476>;
