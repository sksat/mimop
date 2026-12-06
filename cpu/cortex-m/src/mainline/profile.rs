use super::decode::DecodedInsn;
use super::execute::CpuError;
use super::state::CpuState;
use super::{FpExtension, MainlineArch};
use essiun_core::bus::BusAccessor;
use std::fmt::Debug;

/// Static Mainline implementation profile. ISA options (FPU, DSP,
/// Security Extension) and SoC coprocessors plug in here without `dyn`.
/// SoC profiles select their own architecture, FP, and coprocessor options.
/// The shared fused entry lives in `mainline::fused`; generic code is
/// monomorphized in the SoC crate, while non-generic dependency code reaches
/// its fused loops through thin-LTO import (DESIGN.md §10.13).
pub trait MainlineProfile: 'static + Copy + Debug + Eq + Default {
    const ARCH: MainlineArch;
    const FPU: FpExtension;
    type CoprocState: Clone + Debug + PartialEq + Eq + Default;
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
