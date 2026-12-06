//! Armv8-M Mainline / Armv7E-M core shared by SoCs and parameterised by a
//! [`MainlineProfile`].
//! The fused-loop entry is provided by [`mainline_fused_entry!`](crate::mainline_fused_entry)
//! and expanded in each SoC crate so its slow paths retain internal linkage.

pub mod coproc_access;
pub mod cortex_m33;
pub mod cortex_m4f;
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
pub mod fp_regs;
mod fused_entry;
pub mod profile;
pub mod softfp;
pub mod state;
pub mod unmodelled;

pub use cortex_m4f::CortexM4F;
pub use cortex_m33::CortexM33;
pub use profile::MainlineProfile;

/// Mainline architecture selection for instruction admission (Arm ARM
/// DDI 0403 for Armv7E-M; DDI 0553 for Armv8-M Mainline).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainlineArch {
    V7EM,
    V8MMainline,
}

/// Single-precision FP instruction set selection (Arm FP architecture
/// DDI 0403 for FPv4-SP-D16; DDI 0553 for FPv5-SP-D16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpExtension {
    FPv4Sp,
    FPv5Sp,
}

#[cfg(test)]
mod test_profile {
    pub use super::CortexM33 as TestProfile;
}
