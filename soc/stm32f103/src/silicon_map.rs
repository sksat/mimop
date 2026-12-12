//! Medium-density silicon blocks (RM0008 Rev 21 Table 3, DS5319 Table 2).
use crate::memory_map as m;
/// SVD names and peripheral base addresses, including unmodelled slaves.
pub const PERIPHERAL_BASES: &[(u32, &str)] = &[
    (m::TIM2_BASE, "TIM2"),
    (m::TIM3_BASE, "TIM3"),
    (m::TIM4_BASE, "TIM4"),
    (0x4000_2800, "RTC"),
    (0x4000_2c00, "WWDG"),
    (0x4000_3000, "IWDG"),
    (0x4000_3800, "SPI2"),
    (m::USART2_BASE, "USART2"),
    (m::USART3_BASE, "USART3"),
    (0x4000_5400, "I2C1"),
    (0x4000_5800, "I2C2"),
    (0x4000_5c00, "USB"),
    (0x4000_6400, "CAN1"),
    (0x4000_6c00, "BKP"),
    (m::PWR_BASE, "PWR"),
    (m::AFIO_BASE, "AFIO"),
    (m::EXTI_BASE, "EXTI"),
    (m::GPIOA_BASE, "GPIOA"),
    (m::GPIOB_BASE, "GPIOB"),
    (m::GPIOC_BASE, "GPIOC"),
    (m::GPIOD_BASE, "GPIOD"),
    (m::GPIOE_BASE, "GPIOE"),
    (m::ADC1_BASE, "ADC1"),
    (m::ADC2_BASE, "ADC2"),
    (m::TIM1_BASE, "TIM1"),
    (0x4001_3000, "SPI1"),
    (m::USART1_BASE, "USART1"),
    (m::DMA1_BASE, "DMA1"),
    (m::RCC_BASE, "RCC"),
    (m::FLASH_INTERFACE_BASE, "FLASH"),
    (0x4002_3000, "CRC"),
    (m::DBGMCU_BASE, "DBG"),
];

#[derive(Debug, Clone, Copy)]
pub(crate) struct PeripheralBlock {
    pub base: u32,
    pub name: &'static str,
}

/// Leniency applies only to device slaves. The USB packet buffer shares the USB window.
pub fn unmodelled_slave(address: u32) -> bool {
    unmodelled_block(address).is_some()
}
pub(crate) fn unmodelled_block(address: u32) -> Option<PeripheralBlock> {
    let base = address & !0x3ff;
    if matches!(
        base,
        m::USART1_BASE
            | m::USART2_BASE
            | m::USART3_BASE
            | m::PWR_BASE
            | m::AFIO_BASE
            | m::EXTI_BASE
            | m::GPIOA_BASE
            | m::GPIOB_BASE
            | m::GPIOC_BASE
            | m::GPIOD_BASE
            | m::GPIOE_BASE
            | m::ADC1_BASE
            | m::ADC2_BASE
            | m::TIM1_BASE
            | m::TIM2_BASE
            | m::TIM3_BASE
            | m::TIM4_BASE
            | m::DMA1_BASE
            | m::RCC_BASE
            | m::FLASH_INTERFACE_BASE
            | m::DBGMCU_BASE
    ) {
        return None;
    }
    if base == 0x40006000 {
        return Some(PeripheralBlock {
            base,
            name: "USB SRAM",
        });
    }
    PERIPHERAL_BASES
        .iter()
        .find(|&&(b, _)| b == base)
        .map(|&(_, name)| PeripheralBlock { base, name })
}

/// Non-device silicon still faults under lenient MMIO.
pub fn unmodelled_silicon(address: u32) -> bool {
    unmodelled_slave(address)
        || (0x1fff_f000..0x1fff_f800).contains(&address) // System memory
        || (0x1fff_f800..0x1fff_f810).contains(&address) // Option bytes
        || (0xe000_0000..0xe004_0000).contains(&address)
}
