//! ARMv7-M event register and sleep state (DDI 0403E B1.5.17-B1.5.19).
pub use mimop_cortex_m::mainline::sleep::SleepKind;
pub(crate) type SleepState = mimop_cortex_m::mainline::sleep::SleepState<crate::chip::Stm32f103>;
