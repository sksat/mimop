//! PM0253 Cortex-M7 binding required by the shared bus traits.
use essiun_stm32_mainline::{MainlineChip, nvic::NvicGeometry};

#[derive(Debug, Clone, Copy)]
pub struct Stm32h743;
impl MainlineChip for Stm32h743 {
    type Profile = essiun_cortex_m::mainline::CortexM7;
    type Core = essiun_stm32_mainline::scs::CortexM7r1p1Scs;
    type Irqs = Self;
    const MPU_RAZ_WI: bool = false;
    /// 要確認 PM0253 external SysTick divider and calibration before CPU integration.
    const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
    const SYSTICK_CALIB: u32 = 0;
}

/// STM32H743.svd interrupt positions through WAKEUP_PIN. 要確認 reserved
/// positions against the RM0433 vector table before exception delivery.
impl NvicGeometry for Stm32h743 {
    type Words = [u32; 5];
    type Priorities = [u8; 150];
    const IRQ_COUNT: usize = 150;
    const PRIORITY_BITS: u32 = 4;
    const IMPLEMENTED: &'static [u32] =
        &[u32::MAX, 0xffff_fbff, 0xffff_7ff0, 0xb7ff_ffff, 0x0025_ffff];
}
