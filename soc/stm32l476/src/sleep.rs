//! ARMv7-M event register and sleep state (DDI 0403E B1.5.17-B1.5.19).
pub use essiun_stm32_mainline::sleep::SleepKind;
pub(crate) type SleepState = essiun_stm32_mainline::sleep::SleepState<crate::chip::Stm32l476>;
