use crate::bus::Stm32l476Bus;

/// CPU memory view with PPB and bit-band mapping.
pub type CpuBus<'a> = mimop_cortex_m::mainline::cpu_bus::CpuBus<'a, Stm32l476Bus>;
