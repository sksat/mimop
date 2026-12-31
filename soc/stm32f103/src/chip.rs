//! STM32F103 Mainline integration: Cortex-M3 core, RM0008 Table 63 IRQs, SysTick calibration, no MPU.
use mimop_cortex_m::v7m::V7mChip;

/// Selects the shared Mainline glue for this SoC.
#[derive(Debug, Clone, Copy)]
pub struct Stm32f103;

impl V7mChip for Stm32f103 {
    const SUPPORTS_DEEP_SLEEP: bool = true;
    type Profile = mimop_cortex_m::v7m::CortexM3;
    type Irqs = crate::nvic::Stm32f103Irqs;
    type Core = mimop_cortex_m::v7m::scs::CortexM3r1p1Scs;
    // RM0008 Figure 8, HCLK/8 to the Cortex System timer.
    const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
    // PM0056 §4.5.4 specifies 9000 counts at 9 MHz, SKEW=NOREF=0.
    const SYSTICK_CALIB: u32 = 0x2328;
    // No MPU on medium-density F103 (DDI 0403E B3.5.5, DREGION=0).
    const MPU_RAZ_WI: bool = true;
}
