use super::coproc::{self, CoprocPorts};
use super::dcp;
use super::mainline::decode::DecodedInsn;
use super::mainline::execute::CpuError;
use super::mainline::profile::{MainlineProfile, SecurityState};
use super::mainline::state::CpuState;
use super::mainline::{FpExtension, MainlineArch};
use super::rcp;
use mimop_core::bus::BusAccessor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Rp2350M33;

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Rp2350CoprocState {
    /// Double-precision coprocessor instances of this core (DCP is per
    /// core, not shared): `[0]` = Secure instance, reached through CP4 (the
    /// emulator runs everything as Secure, so CP4 always selects it);
    /// `[1]` = Non-secure instance, reached through CP5. See `cpu::dcp`.
    pub dcp: [dcp::DcpState; 2],
    pub security: Option<Box<SecurityExtState>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SecurityExtState {
    ns_sysreg: [u32; 32],
}

impl Rp2350CoprocState {
    pub fn enable_security(&mut self) {
        self.security = Some(Box::default());
    }
}

impl SecurityState for Rp2350CoprocState {
    fn enabled(&self) -> bool {
        self.security.is_some()
    }
    fn read_ns_sysreg(&self, sysm: u8) -> u32 {
        self.security
            .as_ref()
            .map_or(0, |security| security.ns_sysreg[(sysm & 0x1f) as usize])
    }
    fn write_ns_sysreg(&mut self, sysm: u8, value: u32) {
        if let Some(security) = &mut self.security {
            security.ns_sysreg[(sysm & 0x1f) as usize] = value;
        }
    }
}

impl MainlineProfile for Rp2350M33 {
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
    fn direct_elf_core_has_no_security_register_bank() {
        let mut state = Rp2350CoprocState::default();
        assert_eq!(
            std::mem::size_of::<Rp2350CoprocState>(),
            std::mem::size_of::<[dcp::DcpState; 2]>() + std::mem::size_of::<usize>()
        );
        assert!(!state.enabled());
        assert!(state.security.is_none());
        state.enable_security();
        state.write_ns_sysreg(3, 0x1234_5678);
        assert!(state.enabled());
        assert_eq!(state.read_ns_sysreg(3), 0x1234_5678);
    }
}
