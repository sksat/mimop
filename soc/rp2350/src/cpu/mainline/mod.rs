#[path = "../coproc_access.rs"]
pub mod coproc_access;
#[path = "../cortex_m4f.rs"]
pub mod cortex_m4f;
#[path = "../decode.rs"]
pub mod decode;
#[path = "../decode_cache.rs"]
pub mod decode_cache;
#[path = "../decode_int.rs"]
mod decode_int;
#[path = "../dsp.rs"]
pub mod dsp;
#[path = "../exc_return.rs"]
pub mod exc_return;
#[path = "../mainline_exception.rs"]
pub mod exception;
#[path = "../execute.rs"]
pub mod execute;
#[path = "../execute_int.rs"]
mod execute_int;
#[path = "../fetch_policy.rs"]
pub mod fetch_policy;
#[path = "../fp.rs"]
pub mod fp;
#[path = "../fp_regs.rs"]
pub mod fp_regs;
#[path = "../fused_entry.rs"]
mod fused_entry;
#[path = "../profile.rs"]
pub mod profile;
#[path = "../softfp.rs"]
pub mod softfp;
#[path = "../state.rs"]
pub mod state;
#[path = "../unmodelled.rs"]
pub mod unmodelled;

pub use cortex_m4f::CortexM4F;
pub use profile::MainlineProfile;

/// Mainline architecture selection for instruction admission (Arm ARM
/// DDI 0403 for Armv7E-M; DDI 0553 for Armv8-M Mainline).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainlineArch {
    V7EM,
    V8MMainline,
}

/// Single-precision FP instruction set selection (Arm FP architecture
/// DDI 0403 for FPv4-SP-D16; DDI 0553 for FPv5-SP-D16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpExtension {
    FPv4Sp,
    FPv5Sp,
}

#[cfg(test)]
mod test_profile {
    use super::*;
    use essiun_core::bus::BusAccessor;
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct TestProfile;
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum NoCoprocFault {}
    impl MainlineProfile for TestProfile {
        const ARCH: MainlineArch = MainlineArch::V8MMainline;
        const FPU: FpExtension = FpExtension::FPv5Sp;
        type CoprocState = ();
        type CoprocFaultKind = NoCoprocFault;
        type Ports<'a> = ();
        fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
            _state: &mut state::CpuState<Self>,
            _bus: &mut B,
            _ctx: &Ctx,
            _ports: &mut Self::Ports<'_>,
            _insn: &decode::DecodedInsn,
        ) -> Result<bool, execute::CpuError<Self>> {
            Err(execute::CpuError::NoCoprocessor)
        }
    }
}
