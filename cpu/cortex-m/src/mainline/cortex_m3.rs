//! Armv7-M without DSP or FPU (DDI 0403E, Cortex-M3 r1p1 TRM).
//! STM32F103 implements this revision (CPUID 0x411F_C231).

use super::decode::DecodedInsn;
use super::execute::CpuError;
use super::profile::MainlineProfile;
use super::state::CpuState;
use super::{FpExtension, MainlineArch};
use essiun_core::bus::BusAccessor;

/// Cortex-M3 r1p1 instruction profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct CortexM3;

/// No external coprocessor fault exists on this profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CortexM3CoprocFault {}

impl MainlineProfile for CortexM3 {
    const ARCH: MainlineArch = MainlineArch::V7M;
    const FPU: FpExtension = FpExtension::None;
    type CoprocState = ();
    type CoprocFaultKind = CortexM3CoprocFault;
    type Ports<'a> = ();

    fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
        _state: &mut CpuState<Self>,
        _bus: &mut B,
        _ctx: &Ctx,
        _ports: &mut Self::Ports<'_>,
        _insn: &DecodedInsn,
    ) -> Result<bool, CpuError<Self>> {
        Err(CpuError::NoCoprocessor)
    }
}
