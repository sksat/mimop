//! STM32L476 Cortex-M4F integration (RM0351 Rev 9 §6).
use essiun_stm32_mainline::MainlineChip;

/// Selects the shared Mainline glue for this SoC.
#[derive(Debug, Clone, Copy)]
pub struct Stm32l476;

impl MainlineChip for Stm32l476 {
    type Profile = essiun_cortex_m::mainline::CortexM4F;
    type Irqs = crate::nvic::Stm32l476Irqs;
    type Core = essiun_stm32_mainline::scs::CortexM4r0p1Scs;
    const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
    // Model TENMS at reset MSI/8, with an exact reference (SKEW=NOREF=0).
    const SYSTICK_CALIB: u32 = 4_000_000 / 8 / 100 - 1;
    const SUPPORTS_DEEP_SLEEP: bool = true;
    const MPU_REGIONS: usize = 8;
    const MPU_RAZ_WI: bool = false;
}
