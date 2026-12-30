//! The shared Cortex-M3 profile is instantiated inside this SoC crate.
use mimop_cortex_m::v7m;
/// Cortex-M3 execution state.
pub type CpuState = v7m::state::CpuState<v7m::CortexM3>;
/// Cached Cortex-M3 instruction decoder.
pub type DecodeCache = v7m::decode_cache::DecodeCache<v7m::CortexM3>;
/// Shared fused Cortex-M3 entry point.
pub(crate) mod execute {
    pub(crate) use mimop_cortex_m::v7m::fused::execute_one_cached_classified;
}
