//! Armv7E-M with FPv5-D16, independent of any SoC coprocessor wiring.

use super::decode::DecodedInsn;
use super::execute::CpuError;
use super::profile::MainlineProfile;
use super::state::CpuState;
use super::{FpExtension, MainlineArch};
use essiun_core::bus::BusAccessor;

/// Static Cortex-M7 instruction and FP profile for an SoC to reuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct CortexM7;

impl CortexM7 {
    /// Cortex-M7 TRM (Arm DDI 0489), CPUID register. The SoC chooses the
    /// revision-specific value. STM32H743 rev V ships with r1p1.
    pub const CPUID: u32 = 0x411F_C271;
    /// Cortex-M7 TRM r1p1, ID_PFR0 through ID_ISAR4 in DDI0403E B4.1 order.
    pub const FEATURE_IDS: [u32; 13] = [
        0x0000_0030,
        0x0000_0200,
        0x0010_0000,
        0,
        0x0010_0030,
        0,
        0x0100_0000,
        0,
        0x0110_1110,
        0x0211_2000,
        0x2023_2231,
        0x0111_1131,
        0x0131_0132,
    ];
    /// Cortex-M7 TRM (Arm DDI 0489), FPU feature register MVFR0 for FPv5-D16.
    pub const MVFR0: u32 = 0x1011_0221;
    /// Cortex-M7 TRM (Arm DDI 0489), FPU feature register MVFR1 for FPv5-D16.
    pub const MVFR1: u32 = 0x1200_0011;
    /// Cortex-M7 TRM (Arm DDI 0489), FPU feature register MVFR2 for FPv5-D16.
    pub const MVFR2: u32 = 0x0000_0040;
}

/// No external coprocessor fault exists on this profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CortexM7CoprocFault {}

impl MainlineProfile for CortexM7 {
    const ARCH: MainlineArch = MainlineArch::V7EM;
    const FPU: FpExtension = FpExtension::FPv5Dp;
    type CoprocState = ();
    type CoprocFaultKind = CortexM7CoprocFault;
    type Ports<'a> = ();

    fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
        _state: &mut CpuState<Self>,
        _bus: &mut B,
        _ctx: &Ctx,
        _ports: &mut Self::Ports<'_>,
        insn: &DecodedInsn,
    ) -> Result<bool, CpuError<Self>> {
        debug_assert!(matches!(
            insn,
            DecodedInsn::Mcr { .. }
                | DecodedInsn::Mrc { .. }
                | DecodedInsn::Mcrr { .. }
                | DecodedInsn::Mrrc { .. }
                | DecodedInsn::Cdp { .. }
        ));
        // DDI 0403E B3.2.20: CPACR controls access and NOCP. CP8, CP9,
        // CP12-CP15 are Arm-reserved; CP10/CP11 use the FP path.
        Err(CpuError::NoCoprocessor)
    }
}
