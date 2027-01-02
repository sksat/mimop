//! Armv8-M Mainline / Armv7-M / Armv7E-M core shared by SoCs and parameterised by a
//! [`V7mProfile`].
//! The fused-loop entry lives in [`fused`]; SoC tick, bus, and run loops stay
//! in their respective crates.

const BASEPRI_MASK: u8 = 0xf0;
pub mod block;
pub mod coproc_access;
pub mod cortex_m3;
pub mod cortex_m33;
pub mod cortex_m4f;
pub mod cortex_m7;
pub mod debug_regs;
pub mod decode;
pub mod decode_cache;
mod decode_int;
pub mod dsp;
pub mod exc_return;
pub mod exception;
pub mod execute;
mod execute_int;
pub mod fetch_policy;
pub mod fp;
pub mod fp64;
pub mod fp_regs;
pub mod fused;
pub mod pmsav7;
pub mod profile;
pub mod security;
pub mod softfp;
pub mod softfp64;
pub mod state;
mod uop;

pub use cortex_m3::CortexM3;
pub use cortex_m4f::CortexM4F;
pub use cortex_m7::CortexM7;
pub use cortex_m33::CortexM33;
pub use profile::V7mProfile;

/// Mainline architecture selection for instruction admission (Arm ARM
/// DDI 0403 for Armv7-M and Armv7E-M; DDI 0553 for Armv8-M Mainline).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainlineArch {
    V7M,
    V7EM,
    V8MMainline,
}

impl MainlineArch {
    pub const fn is_v7(self) -> bool {
        matches!(self, Self::V7M | Self::V7EM)
    }
}

/// FP instruction set selection (Arm FP architecture
/// DDI 0403 for FPv4-SP-D16; DDI 0553 for FPv5-SP-D16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpExtension {
    None,
    FPv4Sp,
    FPv5Sp,
    /// FPv5-D16 with double precision (Cortex-M7 DP FPU).
    FPv5Dp,
}

impl FpExtension {
    /// Whether the profile supports double-precision data processing.
    pub const fn has_double(self) -> bool {
        matches!(self, Self::FPv5Dp)
    }
}

#[cfg(test)]
mod test_profile {
    pub use super::CortexM33 as TestProfile;
}

pub mod bus;
pub mod cpu_bus;
mod debug;
pub mod delivery;
pub mod elf;
pub mod nvic;
pub mod observe;
pub mod path_counters;
pub mod poll_ff;
pub mod scs;
pub mod sleep;
pub mod system;
/// Core and integration choices for an Armv7-M system.
pub trait V7mChip: 'static {
    /// Instruction-set profile executed by the core.
    type Profile: V7mProfile;
    /// External interrupt positions from the SoC vector table.
    type Irqs: nvic::NvicGeometry + std::fmt::Debug + Clone;
    /// Core-revision SCS registers, shared by every SoC with that core.
    type Core: scs::CoreScs<Profile = Self::Profile>;
    /// Divider from HCLK to the SysTick external reference when CLKSOURCE=0.
    const SYSTICK_REFERENCE_DIVIDER: u32;
    /// SYST_CALIB is independent of SYSTICK_REFERENCE_DIVIDER.
    const SYSTICK_CALIB: u32;
    const DWT_COMPARATORS: bool = false;
    /// SoC can handle SLEEPDEEP after architectural sleep arbitration.
    const SUPPORTS_DEEP_SLEEP: bool = false;
    /// Unified PMSAv7 regions, zero retains the legacy window policy.
    const MPU_REGIONS: usize = 0;
    /// Whether the MPU window reads as zero and ignores writes.
    const MPU_RAZ_WI: bool;
}
