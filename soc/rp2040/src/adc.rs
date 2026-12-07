//! RP2040 ADC peripheral — re-exports the RP ADC model from `rp-common`.

pub use essiun_rp_common::adc::*;

/// ADC base address on RP2040.
pub const ADC_BASE: u32 = 0x4004_c000;
/// Size of the ADC register block (4 KB APB slot).
pub const ADC_SIZE: u32 = 0x1000;
