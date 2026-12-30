//! The shared Cortex-M7 profile is instantiated inside this SoC crate.
use mimop_cortex_m::v7m;
/// Cortex-M7 execution state.
pub type CpuState = v7m::state::CpuState<v7m::CortexM7>;
/// Cached Cortex-M7 instruction decoder.
pub type DecodeCache = v7m::decode_cache::DecodeCache<v7m::CortexM7>;
/// Shared fused Cortex-M7 entry point.
pub(crate) mod execute {
    pub(crate) use mimop_cortex_m::v7m::fused::execute_one_cached_classified;
}
