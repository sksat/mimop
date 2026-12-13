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
