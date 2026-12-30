//! STM32 flash is visible at its physical base and through the boot alias.
use mimop_cortex_m::mainline::bus::V7mBus;
pub fn flash_offset<B: V7mBus>(addr: u32, end: u32) -> Option<usize> {
    if (B::FLASH_BASE..B::FLASH_BASE + B::FLASH_SIZE).contains(&addr)
        && end <= B::FLASH_BASE + B::FLASH_SIZE
    {
        Some((addr - B::FLASH_BASE) as usize)
    } else if addr < B::BOOT_ALIAS_SIZE && end <= B::BOOT_ALIAS_SIZE {
        Some(addr as usize)
    } else {
        None
    }
}
