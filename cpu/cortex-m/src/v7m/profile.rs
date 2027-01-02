use super::decode::DecodedInsn;
use super::execute::CpuError;
use super::security::SecurityBank;
use super::state::CpuState;
use super::{FpExtension, MainlineArch};
use mimop::bus::BusAccessor;
use std::fmt::Debug;

/// Static Mainline implementation profile. ISA options (FPU, DSP,
/// Security Extension) and SoC coprocessors plug in here without `dyn`.
/// SoC profiles select their own architecture, FP, and coprocessor options.
/// The shared fused entry lives in `v7m::fused`; generic code is
/// monomorphized in the SoC crate, while non-generic dependency code reaches
/// its fused loops through thin-LTO import (DESIGN.md §10.13).
pub trait SecurityState {
    /// The banked registers, when the profile has the Security Extension.
    fn bank(&self) -> Option<&SecurityBank> {
        None
    }
    fn bank_mut(&mut self) -> Option<&mut SecurityBank> {
        None
    }
    fn enabled(&self) -> bool {
        self.bank().is_some()
    }
}

impl SecurityState for () {}

impl SecurityState for Option<SecurityBank> {
    fn bank(&self) -> Option<&SecurityBank> {
        self.as_ref()
    }
    fn bank_mut(&mut self) -> Option<&mut SecurityBank> {
        self.as_mut()
    }
}

pub trait V7mProfile: 'static + Copy + Debug + Eq + Default {
    /// The profile implements the Security Extension and executes in Secure state.
    const SECURE: bool = false;
    const ARCH: MainlineArch;
    const FPU: FpExtension;
    type CoprocState: Clone + Debug + PartialEq + Eq + Default + SecurityState;
    type CoprocFaultKind: Copy + Debug + PartialEq + Eq;
    type Ports<'a>: Default;
    fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
        state: &mut CpuState<Self>,
        bus: &mut B,
        ctx: &Ctx,
        ports: &mut Self::Ports<'_>,
        insn: &DecodedInsn,
    ) -> Result<bool, CpuError<Self>>;
}
