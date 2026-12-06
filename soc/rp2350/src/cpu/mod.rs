pub mod coproc;
pub use essiun_cortex_m::mainline::cortex_m4f;
pub mod dcp;
pub mod exception;
pub(crate) mod fetch_window;
pub mod gpioc;
pub use essiun_cortex_m::mainline;
pub mod rcp;
pub mod rp2350_profile;

pub use cortex_m4f::CortexM4F;
pub use mainline::state::ExecMode;
pub use mainline::{decode, dsp, fp, softfp, unmodelled};
pub use rp2350_profile::Rp2350M33;
pub type Apsr = mainline::state::Apsr<Rp2350M33>;
pub type Registers = mainline::state::Registers<Rp2350M33>;
pub type CpuState = mainline::state::CpuState<Rp2350M33>;

pub mod decode_cache {
    pub use super::mainline::decode_cache::ENTRIES;
    pub(crate) use super::mainline::decode_cache::InsnFlags;
    pub type DecodeCache = super::mainline::decode_cache::DecodeCache<super::Rp2350M33>;
}

pub mod state {
    pub use super::mainline::state::ExclusiveTag;
    pub use super::{Apsr, CpuState, ExecMode, Registers};
}
pub mod execute {
    pub use super::mainline::execute::*;
    pub(crate) use super::mainline::fused::execute_one_cached_classified;
    pub type CpuError = super::mainline::execute::CpuError<super::Rp2350M33>;
    #[allow(hidden_glob_reexports)]
    pub(crate) type FusedState = super::mainline::execute::FusedState<super::Rp2350M33>;
}
