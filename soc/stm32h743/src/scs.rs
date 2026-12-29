pub use mimop_stm32_mainline::scs::ScsFlags;

/// Implemented Cortex-M7 system control registers.
pub type Scs = mimop_stm32_mainline::scs::Scs<crate::chip::Stm32h743>;
