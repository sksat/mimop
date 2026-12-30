//! ARMv7-M SoC glue shared by STM32F411 and STM32F103, with STM32F446 next.
//! Shared components include the CPU bus view, NVIC, system control registers,
//! sleep state, exception arbitration and delivery, polling fast-forward proof
//! and execution path counters, ELF loading, lenient MMIO, observed steps
//! and CPU control decisions. Each SoC retains its interrupt geometry,
//! bus decode, peripheral classification and scheduling.

use mimop_cortex_m::mainline::MainlineProfile;

pub mod bus;
pub mod cpu_bus;
pub mod debug;
pub mod elf;
pub mod exception;
pub mod lenient_policy;
pub mod nvic;
pub mod observe;
#[doc(hidden)]
pub mod path_counters;
pub mod poll_ff;
pub mod scs;
pub mod sleep;
pub mod system;

/// Core and integration choices for an STM32 Mainline SoC.
pub trait MainlineChip: 'static {
    /// Instruction-set profile executed by the core.
    type Profile: MainlineProfile;
    /// External interrupt positions from the SoC vector table.
    type Irqs: nvic::NvicGeometry + std::fmt::Debug + Clone;
    /// Core-revision SCS registers, shared by every SoC with that core.
    type Core: scs::CoreScs<Profile = Self::Profile>;
    /// Divider from HCLK to the SysTick external reference when CLKSOURCE=0.
    const SYSTICK_REFERENCE_DIVIDER: u32;
    /// SYST_CALIB is independent of SYSTICK_REFERENCE_DIVIDER.
    const SYSTICK_CALIB: u32;
    /// SoC can handle SLEEPDEEP after architectural sleep arbitration.
    const SUPPORTS_DEEP_SLEEP: bool = false;
    /// Unified PMSAv7 regions, zero retains the legacy window policy.
    const MPU_REGIONS: usize = 0;
    /// Whether the MPU window reads as zero and ignores writes.
    const MPU_RAZ_WI: bool;
}
pub mod bmp;
pub mod flash_wait;
