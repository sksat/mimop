//! Lenient MMIO for the STM32L476 peripheral map.
use crate::{chip::Stm32l476, silicon_map};
use essiun_stm32_mainline::lenient_policy::{PeripheralBlock, SiliconMap, Stm32Policy as Policy};

impl SiliconMap for Stm32l476 {
    fn unmodelled_block(target: u32) -> Option<PeripheralBlock> {
        silicon_map::unmodelled_block(target)
    }

    fn unmodelled_slave(target: u32) -> bool {
        silicon_map::unmodelled_slave(target)
    }
}

/// Lenient MMIO policy over the STM32L476 silicon map.
pub type Stm32Policy = Policy<Stm32l476>;
