use crate::bus::Stm32l476Bus;

/// CPU memory view with PPB and bit-band mapping.
pub type CpuBus<'a> = essiun_stm32_mainline::cpu_bus::CpuBus<'a, Stm32l476Bus>;
