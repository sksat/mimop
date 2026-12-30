pub use mimop_cortex_m::mainline::scs::ScsFlags;

/// Implemented Cortex-M7 system control registers.
pub type Scs = mimop_cortex_m::mainline::scs::Scs<crate::chip::Stm32h743>;
