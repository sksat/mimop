//! The shared Cortex-M7 profile is instantiated inside this SoC crate.
use essiun_cortex_m::mainline;
/// Cortex-M7 execution state.
pub type CpuState = mainline::state::CpuState<mainline::CortexM7>;
/// Cached Cortex-M7 instruction decoder.
pub type DecodeCache = mainline::decode_cache::DecodeCache<mainline::CortexM7>;
/// Shared fused Cortex-M7 entry point.
pub(crate) mod execute {
    pub(crate) use essiun_cortex_m::mainline::fused::execute_one_cached_classified;
}
