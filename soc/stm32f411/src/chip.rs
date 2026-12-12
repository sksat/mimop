//! STM32F411 Mainline integration: Cortex-M4F core, RM0383 Table 37 IRQs, SysTick calibration.
use essiun_stm32_mainline::MainlineChip;

/// Selects the shared Mainline glue for this SoC.
#[derive(Debug, Clone, Copy)]
pub struct Stm32f411;

impl MainlineChip for Stm32f411 {
    type Profile = essiun_cortex_m::mainline::CortexM4F;
    type Irqs = crate::nvic::Stm32f411Irqs;
    type Core = essiun_stm32_mainline::scs::CortexM4r0p1Scs;
    // RM0383 clock tree, SysTick = AHB/8.
    const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
    // RM0383 §10.1.1: TENMS = 12500 at the 12.5 MHz HCLK/8 maximum.
    const SYSTICK_CALIB: u32 = 12500;
    const MPU_RAZ_WI: bool = false;
}
