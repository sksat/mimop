//! Implemented silicon peripheral blocks from STM32F411.svd and RM0383 Table 1.
use crate::{memory_map as m, tim::TimId};

/// SVD peripheral bases used to cross-check the RM0383 bus map.
pub const PERIPHERAL_BASES: &[(u32, &str)] = &[
    (TimId::Two.base(), "TIM2"),
    (TimId::Three.base(), "TIM3"),
    (TimId::Four.base(), "TIM4"),
    (TimId::Five.base(), "TIM5"),
    (0x40002800, "RTC"),
    (0x40002c00, "WWDG"),
    (0x40003000, "IWDG"),
    (0x40003400, "I2S2ext"),
    (0x40003800, "SPI2"),
    (0x40003c00, "SPI3"),
    (0x40004000, "I2S3ext"),
    (0x40004400, "USART2"),
    (0x40005400, "I2C1"),
    (0x40005800, "I2C2"),
    (0x40005c00, "I2C3"),
    (m::PWR_BASE, "PWR"),
    (TimId::One.base(), "TIM1"),
    (0x40010400, "TIM8"),
    (0x40011000, "USART1"),
    (0x40011400, "USART6"),
    (0x40012000, "ADC1"),
    (0x40012300, "ADC_Common"),
    (0x40012c00, "SDIO"),
    (0x40013000, "SPI1"),
    (0x40013400, "SPI4"),
    (0x40013800, "SYSCFG"),
    (0x40013c00, "EXTI"),
    (TimId::Nine.base(), "TIM9"),
    (TimId::Ten.base(), "TIM10"),
    (TimId::Eleven.base(), "TIM11"),
    (0x40015000, "SPI5"),
    (0x40020000, "GPIOA"),
    (0x40020400, "GPIOB"),
    (0x40020800, "GPIOC"),
    (0x40020c00, "GPIOD"),
    (0x40021000, "GPIOE"),
    (0x40021c00, "GPIOH"),
    (0x40023000, "CRC"),
    (0x40023800, "RCC"),
    (0x40023c00, "FLASH"),
    (0x40026000, "DMA1"),
    (0x40026400, "DMA2"),
    (0x50000000, "OTG_FS_GLOBAL"),
    (0x50000400, "OTG_FS_HOST"),
    (0x50000800, "OTG_FS_DEVICE"),
    (0x50000e00, "OTG_FS_PWRCLK"),
    (0xe0042000, "DBG"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PeripheralBlock {
    pub base: u32,
    pub name: &'static str,
}

/// Distinguish a device peripheral slave from an unpopulated bus hole.
/// Flash, system memory, OTP and PPB are not candidates for lenient MMIO.
pub fn unmodelled_slave(address: u32) -> bool {
    unmodelled_block(address).is_some()
}

pub(crate) fn unmodelled_block(address: u32) -> Option<PeripheralBlock> {
    if !(0x4000_0000..0x6000_0000).contains(&address)
        || (0x4001_3800..0x4001_4000).contains(&address)
        || (m::DMA1_BASE..m::DMA2_BASE + 0x400).contains(&address)
        || (m::PWR_BASE..m::PWR_BASE + m::PWR_SIZE).contains(&address)
        || TimId::ALL
            .iter()
            .any(|tim| (tim.base()..tim.base() + 0x400).contains(&address))
    {
        return None;
    }
    // ADC_Common and the OTG FS host/device/power blocks nest inside the
    // ADC1 and OTG_FS_GLOBAL ranges; the innermost (highest) base names the
    // block in lenient warnings.
    PERIPHERAL_BASES
        .iter()
        .filter(|&&(base, _)| (base..base + block_size(base)).contains(&address))
        .max_by_key(|&&(base, _)| base)
        .map(|&(base, name)| PeripheralBlock { base, name })
}

/// Keep the existing visible halt classification for unmodelled non-device
/// silicon separate from the device-only lenient gate.
pub(crate) fn unmodelled_silicon(address: u32) -> bool {
    unmodelled_slave(address)
        || (0x0808_0000..0x0820_0000).contains(&address)
        || (0x1fff_0000..0x2000_0000).contains(&address)
        || (0xe000_0000..0xe004_0000).contains(&address)
        || (m::DBGMCU_BASE..m::DBGMCU_BASE + 0x400).contains(&address)
}

fn block_size(base: u32) -> u32 {
    match base {
        // RM0383 Table 1 assigns the whole 256 KiB AHB2 window to OTG FS.
        0x5000_0000 => 0x40000,
        // ADC common registers occupy the last quarter of the ADC1 block.
        0x4001_2300 => 0x100,
        _ => 0x400,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_blocks_resolve_to_the_innermost_name() {
        for (address, name) in [
            (0x4001_2000, "ADC1"),
            (0x4001_2304, "ADC_Common"),
            (0x5000_0000, "OTG_FS_GLOBAL"),
            (0x5000_0404, "OTG_FS_HOST"),
            (0x5000_0804, "OTG_FS_DEVICE"),
            (0x5000_0e00, "OTG_FS_PWRCLK"),
            (0x5000_2000, "OTG_FS_GLOBAL"),
        ] {
            assert_eq!(unmodelled_block(address).map(|b| b.name), Some(name));
        }
    }
}
