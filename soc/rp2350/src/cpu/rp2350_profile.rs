use super::coproc::{self, CoprocPorts};
use super::dcp;
use super::mainline::decode::DecodedInsn;
use super::mainline::execute::CpuError;
use super::mainline::profile::MainlineProfile;
use super::mainline::state::CpuState;
use super::mainline::{FpExtension, MainlineArch};
use super::rcp;
use essiun_core::bus::BusAccessor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Rp2350M33;

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Rp2350CoprocState {
    /// Double-precision coprocessor instances of this core (DCP is per
    /// core, not shared): `[0]` = Secure instance, reached through CP4 (the
    /// emulator runs everything as Secure, so CP4 always selects it);
    /// `[1]` = Non-secure instance, reached through CP5. See `cpu::dcp`.
    pub dcp: [dcp::DcpState; 2],
}

impl MainlineProfile for Rp2350M33 {
    const ARCH: MainlineArch = MainlineArch::V8MMainline;
    const FPU: FpExtension = FpExtension::FPv5Sp;
    type CoprocState = Rp2350CoprocState;
    type CoprocFaultKind = rcp::RcpFaultKind;
    type Ports<'a> = CoprocPorts<'a>;
    fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
        state: &mut CpuState<Self>,
        bus: &mut B,
        ctx: &Ctx,
        ports: &mut Self::Ports<'_>,
        insn: &DecodedInsn,
    ) -> Result<bool, CpuError<Self>> {
        coproc::execute(state, bus, ctx, ports, insn)
    }
}
