use mimop::bus::BusAccessor;
use mimop_cortex_m::v7m::cortex_m33::CortexM33CoprocFault;
use mimop_cortex_m::v7m::execute::CpuError;
use mimop_cortex_m::v7m::profile::V7mProfile;
use mimop_cortex_m::v7m::state::CpuState;
use mimop_cortex_m::v7m::{FpExtension, MainlineArch, decode::DecodedInsn};
/// The M33 of the RP2350 without its coprocessors. The `CortexM33` of the
/// crate has no Security extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SecureM33;

impl V7mProfile for SecureM33 {
    const SECURE: bool = true;
    const ARCH: MainlineArch = MainlineArch::V8MMainline;
    const FPU: FpExtension = FpExtension::FPv5Sp;
    type CoprocState = ();
    type CoprocFaultKind = CortexM33CoprocFault;
    type Ports<'a> = ();

    fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
        _: &mut CpuState<Self>,
        _: &mut B,
        _: &Ctx,
        _: &mut (),
        _: &DecodedInsn,
    ) -> Result<bool, CpuError<Self>> {
        unreachable!("external coprocessors are outside the CPU test profile")
    }
}
