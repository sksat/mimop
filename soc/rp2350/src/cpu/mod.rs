pub mod coproc;
pub use mimop_cortex_m::v7m::cortex_m4f;
pub mod dcp;
pub mod exception;
pub(crate) mod fetch_window;
pub mod gpioc;
pub use mimop_cortex_m::v7m;
pub mod rcp;
pub mod rp2350_profile;

pub use cortex_m4f::CortexM4F;
pub use rp2350_profile::Rp2350M33;
pub use v7m::state::ExecMode;
pub use v7m::{decode, dsp, fp, softfp};
pub type Apsr = v7m::state::Apsr<Rp2350M33>;
pub type Registers = v7m::state::Registers<Rp2350M33>;
pub type CpuState = v7m::state::CpuState<Rp2350M33>;

pub mod decode_cache {
    pub use super::v7m::decode_cache::ENTRIES;
    pub(crate) use super::v7m::decode_cache::InsnFlags;
    pub type DecodeCache = super::v7m::decode_cache::DecodeCache<super::Rp2350M33>;
}

pub mod state {
    pub use super::v7m::state::ExclusiveTag;
    pub use super::{Apsr, CpuState, ExecMode, Registers};
}
pub mod execute {
    pub use super::v7m::execute::*;
    pub(crate) use super::v7m::fused::execute_one_cached_classified;
    pub type CpuError = super::v7m::execute::CpuError<super::Rp2350M33>;
    #[allow(hidden_glob_reexports)]
    pub(crate) type FusedState = super::v7m::execute::FusedState<super::Rp2350M33>;
}
