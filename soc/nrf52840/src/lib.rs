//! Emulator for the Nordic nRF52840 microcontroller.

mod board;
mod bus;
mod clock;
mod system;
pub use system::System;
mod usbd;
pub use board::{Board, Wiring};

use mimop_cortex_m::v7m::{V7mChip, nvic::NvicGeometry, scs::CortexM4r0p1Scs};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip;
impl V7mChip for Chip {
    type Profile = mimop_cortex_m::v7m::CortexM4F;
    type Core = CortexM4r0p1Scs;
    type Irqs = Chip;
    const SYSTICK_REFERENCE_DIVIDER: u32 = 1;
    const SYSTICK_CALIB: u32 = 1 << 31;
    const DWT_COMPARATORS: bool = true;
    const MPU_REGIONS: usize = 8;
    const MPU_RAZ_WI: bool = false;
}
impl NvicGeometry for Chip {
    type Words = [u32; 2];
    type Priorities = [u8; 48];
    const IRQ_COUNT: usize = 48;
    const PRIORITY_BITS: u32 = 3;
    const IMPLEMENTED: &'static [u32] = &[0x3fff_ffff, 0xa7ff];
}
#[cfg(test)]
mod contracts;
mod ip;

pub use mimop_cortex_m::bmp::Target;
