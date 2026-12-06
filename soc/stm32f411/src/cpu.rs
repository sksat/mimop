//! The shared Cortex-M4F profile is instantiated inside this SoC crate.
use essiun_cortex_m::mainline;
/// Cortex-M4F execution state.
pub type CpuState = mainline::state::CpuState<mainline::CortexM4F>;
/// Cached Cortex-M4F instruction decoder.
pub type DecodeCache = mainline::decode_cache::DecodeCache<mainline::CortexM4F>;
/// Shared fused Cortex-M4F entry point.
pub(crate) mod execute {
    pub(crate) use essiun_cortex_m::mainline::fused::execute_one_cached_classified;
}
