use super::coproc::{self, CoprocPorts};
use super::dcp;
use super::rcp;
use super::v7m::decode::DecodedInsn;
use super::v7m::execute::CpuError;
use super::v7m::profile::{SecurityState, V7mProfile};
use super::v7m::security::SecurityBank;
use super::v7m::state::CpuState;
use super::v7m::{FpExtension, MainlineArch};
use mimop::bus::BusAccessor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Rp2350M33;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rp2350CoprocState {
    /// Double-precision coprocessor instances of this core (DCP is per
    /// core, not shared): Secure, then Non-secure. CP4 selects the one of
    /// the current state, CP5 always the Non-secure one. See `cpu::dcp`.
    pub dcp: [dcp::DcpState; 2],
    /// The registers of the other security state. `None` only in the
    /// checkpoint of a dual-core quantum, which leaves them in the core.
    pub security: Option<Box<SecurityBank>>,
}

impl Default for Rp2350CoprocState {
    fn default() -> Self {
        Self {
            dcp: Default::default(),
            security: Some(Box::default()),
        }
    }
}

impl SecurityState for Rp2350CoprocState {
    #[inline(always)]
    fn bank(&self) -> Option<&SecurityBank> {
        self.security.as_deref()
    }
    fn bank_mut(&mut self) -> Option<&mut SecurityBank> {
        self.security.as_deref_mut()
    }
    #[inline(always)]
    fn enabled(&self) -> bool {
        self.security.is_some()
    }
}

impl V7mProfile for Rp2350M33 {
    const SECURE: bool = true;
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

#[cfg(test)]
mod security_layout_tests {
    use super::*;

    #[test]
    fn every_core_has_the_security_register_bank() {
        let state = Rp2350CoprocState::default();
        assert_eq!(
            std::mem::size_of::<Rp2350CoprocState>(),
            std::mem::size_of::<[dcp::DcpState; 2]>() + std::mem::size_of::<usize>()
        );
        assert!(state.enabled());
    }
}
