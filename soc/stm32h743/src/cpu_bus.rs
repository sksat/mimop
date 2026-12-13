use crate::bus::Stm32h743Bus;

/// CPU memory view with PPB and no bit-band aliases.
pub type CpuBus<'a> = essiun_stm32_mainline::cpu_bus::CpuBus<'a, Stm32h743Bus>;
