use super::decode::DecodedInsn;
use super::execute::CpuError;
use super::state::CpuState;
use super::{FpExtension, MainlineArch};
use mimop_core::bus::BusAccessor;
use std::fmt::Debug;

/// Static Mainline implementation profile. ISA options (FPU, DSP,
/// Security Extension) and SoC coprocessors plug in here without `dyn`.
/// SoC profiles select their own architecture, FP, and coprocessor options.
/// The shared fused entry lives in `mainline::fused`; generic code is
/// monomorphized in the SoC crate, while non-generic dependency code reaches
/// its fused loops through thin-LTO import (DESIGN.md §10.13).
pub trait SecurityState {
    fn enabled(&self) -> bool {
        false
    }
    fn read_ns_sysreg(&self, _sysm: u8) -> u32 {
        0
    }
    fn write_ns_sysreg(&mut self, _sysm: u8, _value: u32) {}
}

impl SecurityState for () {}

pub trait MainlineProfile: 'static + Copy + Debug + Eq + Default {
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
