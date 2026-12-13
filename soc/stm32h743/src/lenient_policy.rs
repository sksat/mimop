//! Lenient MMIO for the STM32H743 peripheral map.
use crate::{chip::Stm32h743, silicon_map};
use essiun_stm32_mainline::lenient_policy::{PeripheralBlock, SiliconMap, Stm32Policy as Policy};

impl SiliconMap for Stm32h743 {
    const BIT_BAND: bool = false;
    fn reject_write(address: u32, width: u8, value: u32) -> bool {
        let mask = u32::MAX >> (32 - width as u32 * 8);
        let bits = (value & mask) << ((address & 3) * 8);
        silicon_map::dma_control(address).is_some_and(|(_, _, triggers)| bits & triggers != 0)
    }

    fn unmodelled_block(target: u32) -> Option<PeripheralBlock> {
        silicon_map::unmodelled_block(target)
    }

    fn unmodelled_slave(target: u32) -> bool {
        silicon_map::unmodelled_slave(target)
    }
}

/// Lenient MMIO policy over the STM32H743 silicon map.
pub type Stm32Policy = Policy<Stm32h743>;
