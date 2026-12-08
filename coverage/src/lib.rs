//! Exact retired-instruction coverage and best-effort virtual-time profiling.
pub mod collector;
pub mod elf;
pub mod folded;
pub mod isa;
pub mod json;
pub mod lcov;
pub mod lines;
pub mod report;
pub mod symbols;

pub use collector::{Collector, Summary};
pub use elf::{CodeImage, FirmwareInfo, Isa};
pub use symbols::{SymId, Symbols};
