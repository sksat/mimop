//! Instruction-count gate for emulator workloads. Callgrind supplies repeatable
//! host Ir counts where hosted runners cannot expose PMU counters. Collection
//! toggles only within `essiun_icount_measured`, after firmware load and warmup.
//! The denominator is actual elapsed emulated ticks because guest instructions
//! and interrupts can advance time by different amounts.

pub mod baseline;
pub mod callgrind;
pub mod fingerprint;
pub mod gate;
pub mod workloads;
/// Compiler version embedded when the gate is built.
pub const BUILD_RUSTC: &str = env!("ESSIUN_BUILD_RUSTC");
