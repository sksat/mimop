pub use essiun_stm32_mainline::scs::ScsFlags;

/// Implemented Cortex-M7 system control registers.
pub type Scs = essiun_stm32_mainline::scs::Scs<crate::chip::Stm32h743>;
