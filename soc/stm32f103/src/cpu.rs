//! The shared Cortex-M3 profile is instantiated inside this SoC crate.
use essiun_cortex_m::mainline;
/// Cortex-M3 execution state.
pub type CpuState = mainline::state::CpuState<mainline::CortexM3>;
/// Cached Cortex-M3 instruction decoder.
pub type DecodeCache = mainline::decode_cache::DecodeCache<mainline::CortexM3>;
/// Shared fused Cortex-M3 entry point.
pub(crate) mod execute {
    pub(crate) use essiun_cortex_m::mainline::fused::execute_one_cached_classified;
}
