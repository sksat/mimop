//! The shared Cortex-M4F profile is instantiated inside this SoC crate.
use mimop_cortex_m::v7m;
/// Cortex-M4F execution state.
pub type CpuState = v7m::state::CpuState<v7m::CortexM4F>;
/// Cached Cortex-M4F instruction decoder.
pub type DecodeCache = v7m::decode_cache::DecodeCache<v7m::CortexM4F>;
/// Shared fused Cortex-M4F entry point.
pub(crate) mod execute {
    pub(crate) use mimop_cortex_m::v7m::fused::execute_one_cached_classified;
}
