//! Lenient MMIO for the STM32H743 peripheral map.
use crate::{chip::Stm32h743, silicon_map};
use essiun_stm32_mainline::lenient_policy::{PeripheralBlock, SiliconMap, Stm32Policy as Policy};

impl SiliconMap for Stm32h743 {
    const BIT_BAND: bool = false;
    fn unmodelled_block(target: u32) -> Option<PeripheralBlock> {
        silicon_map::unmodelled_block(target)
    }

    fn unmodelled_slave(target: u32) -> bool {
        silicon_map::unmodelled_slave(target)
    }
}

/// Lenient MMIO policy over the STM32H743 silicon map.
pub type Stm32Policy = Policy<Stm32h743>;
