//! Armv7E-M with FPv4-SP-D16, independent of any SoC coprocessor wiring.

use super::mainline::decode::DecodedInsn;
use super::mainline::execute::CpuError;
use super::mainline::profile::MainlineProfile;
use super::mainline::state::CpuState;
use super::mainline::{FpExtension, MainlineArch};
use essiun_core::bus::BusAccessor;

/// Static Cortex-M4F instruction and FP profile for an SoC to reuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CortexM4F;

/// No external coprocessor fault exists on this profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CortexM4FCoprocFault {}

impl MainlineProfile for CortexM4F {
    const ARCH: MainlineArch = MainlineArch::V7EM;
    const FPU: FpExtension = FpExtension::FPv4Sp;
    type CoprocState = ();
    type CoprocFaultKind = CortexM4FCoprocFault;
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
