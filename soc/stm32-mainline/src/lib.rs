//! ARMv7-M SoC glue shared by STM32F411 and STM32F103, with STM32F446 next.
//! The NVIC and execution path counters live here. Each SoC retains its
//! interrupt geometry, bus decode and scheduling.

pub mod nvic;
#[doc(hidden)]
pub mod path_counters;
