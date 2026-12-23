//! PM0253 Cortex-M7 binding required by the shared bus traits.
use essiun_stm32_mainline::{MainlineChip, nvic::NvicGeometry};

#[derive(Debug, Clone, Copy)]
pub struct Stm32h743;
impl MainlineChip for Stm32h743 {
    type Profile = essiun_cortex_m::mainline::CortexM7;
    type Core = essiun_stm32_mainline::scs::CortexM7r1p1Scs;
    type Irqs = Self;
    const SUPPORTS_DEEP_SLEEP: bool = true;
    const MPU_REGIONS: usize = 16;
    const MPU_RAZ_WI: bool = false;
    /// RM0433 Rev 9 §8.5.6 Figure 49 p.351. The reference is sys_d1cpre_ck divided by eight.
    const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
    /// RM0433 Rev 9 §19.1.1 p.752 fixes calibration at 1 ms at 1 MHz.
    const SYSTICK_CALIB: u32 = 0x3e8;
}

/// RM0433 Rev 9 §19.1.2 Table 147 p.760 ends at WKUP (149).
/// Five 32-line groups imply ICTR.ITLINESNUM = 4.
impl NvicGeometry for Stm32h743 {
    type Words = [u32; 5];
    type Priorities = [u8; 150];
    const OPTIONAL_IRQ: Option<usize> = Some(79);
    const IRQ_COUNT: usize = 150;
    const PRIORITY_BITS: u32 = 4;
    const IMPLEMENTED: &'static [u32] =
        &[u32::MAX, 0xffff_fbff, 0xffff_7ff0, 0xb7ff_ffff, 0x0025_ffff];
}
