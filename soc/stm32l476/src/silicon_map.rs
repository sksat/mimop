//! RM0351 Rev 9 §2 and STM32L476.svd. Multiple slaves share some 1 KiB slots.
use crate::memory_map as m;
use mimop_stm32_common::lenient_policy::PeripheralBlock;
pub const PERIPHERAL_BASES: &[(u32, &str)] = &[
    (m::TIM2_BASE, "TIM2"),
    (m::TIM3_BASE, "TIM3"),
    (m::TIM4_BASE, "TIM4"),
    (m::TIM5_BASE, "TIM5"),
    (m::TIM6_BASE, "TIM6"),
    (m::TIM7_BASE, "TIM7"),
    (m::LCD_BASE, "LCD"),
    (m::RTC_BASE, "RTC"),
    (m::WWDG_BASE, "WWDG"),
    (m::IWDG_BASE, "IWDG"),
    (m::SPI2_BASE, "SPI2"),
    (m::SPI3_BASE, "SPI3"),
    (m::USART2_BASE, "USART2"),
    (m::USART3_BASE, "USART3"),
    (m::UART4_BASE, "UART4"),
    (m::UART5_BASE, "UART5"),
    (m::I2C1_BASE, "I2C1"),
    (m::I2C2_BASE, "I2C2"),
    (m::I2C3_BASE, "I2C3"),
    (m::CRS_BASE, "CRS"),
    (m::CAN1_BASE, "CAN1"),
    (m::PWR_BASE, "PWR"),
    (m::DAC_BASE, "DAC"),
    (m::OPAMP_BASE, "OPAMP"),
    (m::LPTIM1_BASE, "LPTIM1"),
    (m::LPUART1_BASE, "LPUART1"),
    (m::SWPMI1_BASE, "SWPMI1"),
    (m::LPTIM2_BASE, "LPTIM2"),
    (m::SYSCFG_BASE, "SYSCFG"),
    (m::VREFBUF_BASE, "VREFBUF"),
    (m::COMP_BASE, "COMP"),
    (m::EXTI_BASE, "EXTI"),
    (m::FIREWALL_BASE, "FIREWALL"),
    (m::SDMMC1_BASE, "SDMMC1"),
    (m::TIM1_BASE, "TIM1"),
    (m::SPI1_BASE, "SPI1"),
    (m::TIM8_BASE, "TIM8"),
    (m::USART1_BASE, "USART1"),
    (m::TIM15_BASE, "TIM15"),
    (m::TIM16_BASE, "TIM16"),
    (m::TIM17_BASE, "TIM17"),
    (m::SAI1_BASE, "SAI1"),
    (m::SAI2_BASE, "SAI2"),
    (m::DFSDM1_BASE, "DFSDM1"),
    (m::DMA1_BASE, "DMA1"),
    (m::DMA2_BASE, "DMA2"),
    (m::RCC_BASE, "RCC"),
    (m::FLASH_INTERFACE_BASE, "FLASH"),
    (m::CRC_BASE, "CRC"),
    (m::TSC_BASE, "TSC"),
    (m::GPIOA_BASE, "GPIOA"),
    (m::GPIOB_BASE, "GPIOB"),
    (m::GPIOC_BASE, "GPIOC"),
    (m::GPIOD_BASE, "GPIOD"),
    (m::GPIOE_BASE, "GPIOE"),
    (m::GPIOF_BASE, "GPIOF"),
    (m::GPIOG_BASE, "GPIOG"),
    (m::GPIOH_BASE, "GPIOH"),
    (m::OTG_FS_GLOBAL_BASE, "OTG_FS_GLOBAL"),
    (m::OTG_FS_HOST_BASE, "OTG_FS_HOST"),
    (m::OTG_FS_DEVICE_BASE, "OTG_FS_DEVICE"),
    (m::OTG_FS_PWRCLK_BASE, "OTG_FS_PWRCLK"),
    (m::ADC1_BASE, "ADC1"),
    (m::ADC2_BASE, "ADC2"),
    (m::ADC3_BASE, "ADC3"),
    (m::ADC_COMMON_BASE, "ADC_Common"),
    (m::DCMI_BASE, "DCMI"),
    (m::AES_BASE, "AES"),
    (m::RNG_BASE, "RNG"),
    (m::FMC_BASE, "FMC"),
    (m::QUADSPI_BASE, "QUADSPI"),
    (m::DBGMCU_BASE, "DBGMCU"),
];
pub fn unmodelled_slave(address: u32) -> bool {
    unmodelled_block(address).is_some()
}
pub(crate) fn unmodelled_block(address: u32) -> Option<PeripheralBlock> {
    let i = PERIPHERAL_BASES.partition_point(|&(base, _)| base <= address);
    let &(base, name) = PERIPHERAL_BASES.get(i.checked_sub(1)?)?;
    let size = match base {
        m::FMC_BASE | m::QUADSPI_BASE => 4096,
        _ => 1024 - (base & 1023),
    };
    if address - base >= size
        || address.wrapping_sub(m::OTG_FS_GLOBAL_BASE) < 65536
        || (m::GPIOA_BASE..=m::GPIOH_BASE).contains(&base)
        || crate::tim::TimId::decode(address).is_some()
        || matches!(
            base,
            m::CAN1_BASE
                | m::ADC1_BASE
                | m::DAC_BASE
                | m::OPAMP_BASE
                | m::VREFBUF_BASE
                | m::COMP_BASE
                | m::DFSDM1_BASE
                | m::IWDG_BASE
                | m::LPTIM1_BASE
                | m::LPTIM2_BASE
                | m::RTC_BASE
                | m::CRC_BASE
                | m::WWDG_BASE
                | m::ADC2_BASE
                | m::ADC3_BASE
                | m::ADC_COMMON_BASE
                | m::RCC_BASE
                | m::FMC_BASE
                | m::DMA1_BASE
                | m::DMA2_BASE
                | m::PWR_BASE
                | m::SYSCFG_BASE
                | m::EXTI_BASE
                | m::SPI1_BASE
                | m::SAI1_BASE
                | m::SAI2_BASE
                | m::SPI2_BASE
                | m::SPI3_BASE
                | m::I2C1_BASE
                | m::I2C2_BASE
                | m::I2C3_BASE
                | m::USART1_BASE
                | m::USART2_BASE
                | m::USART3_BASE
                | m::UART4_BASE
                | m::UART5_BASE
                | m::LPUART1_BASE
                | m::DBGMCU_BASE
        )
        || (base == m::FLASH_INTERFACE_BASE
            && matches!((address - base) & !3, 0 | 8 | 12 | 16 | 20 | 24 | 32..=48 | 68..=80))
    {
        return None;
    }
    Some(PeripheralBlock { base, name })
}
