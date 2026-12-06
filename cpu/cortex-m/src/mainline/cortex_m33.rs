//! Armv8-M Mainline with FPv5-SP-D16, independent of any SoC coprocessor wiring.

use super::decode::DecodedInsn;
use super::execute::CpuError;
use super::profile::MainlineProfile;
use super::state::CpuState;
use super::{FpExtension, MainlineArch};
use essiun_core::bus::BusAccessor;

/// Coprocessor-less Cortex-M33 profile (Armv8-M Mainline, DDI 0553).
/// SoCs with vendor coprocessors, such as RP2350, define their own profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CortexM33;

/// No external coprocessor fault exists on this profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CortexM33CoprocFault {}

impl MainlineProfile for CortexM33 {
    const ARCH: MainlineArch = MainlineArch::V8MMainline;
    const FPU: FpExtension = FpExtension::FPv5Sp;
    type CoprocState = ();
    type CoprocFaultKind = CortexM33CoprocFault;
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
        // CPACR controls access and NOCP (DDI 0553). CP8, CP9,
        // CP12-CP15 are Arm-reserved; CP10/CP11 use the FP path.
        Err(CpuError::NoCoprocessor)
    }
}
