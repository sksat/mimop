//! Shared Cortex-M CPU cores let RP2040, RP2350, and future STM32 SoCs implement
//! the architecture once. SoC-specific tick, bus, and fused loops remain in
//! their SoC crates.

pub mod v6m;
