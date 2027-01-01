//! RM0433 §2.3 device windows, ordered by STM32H743.svd base address.
use mimop_stm32_common::lenient_policy::PeripheralBlock;
pub const PERIPHERAL_BASES: &[(u32, &str)] = &[
    (0x4000_0000, "TIM2"),
    (0x4000_0400, "TIM3"),
    (0x4000_0800, "TIM4"),
    (0x4000_0c00, "TIM5"),
    (0x4000_1000, "TIM6"),
    (0x4000_1400, "TIM7"),
    (0x4000_1800, "TIM12"),
    (0x4000_1c00, "TIM13"),
    (0x4000_2000, "TIM14"),
    (0x4000_2400, "LPTIM1"),
    (0x4000_3800, "SPI2"),
    (0x4000_3c00, "SPI3"),
    (0x4000_4000, "SPDIFRX"),
    (0x4000_4400, "USART2"),
    (0x4000_4800, "USART3"),
    (0x4000_4c00, "UART4"),
    (0x4000_5000, "UART5"),
    (0x4000_5400, "I2C1"),
    (0x4000_5800, "I2C2"),
    (0x4000_5c00, "I2C3"),
    (0x4000_6c00, "CEC"),
    (0x4000_7400, "DAC"),
    (0x4000_7800, "UART7"),
    (0x4000_7c00, "UART8"),
    (0x4000_8400, "CRS"),
    (0x4000_8800, "SWPMI"),
    (0x4000_9000, "OPAMP"),
    (0x4000_9400, "MDIOS"),
    (0x4000_a000, "FDCAN1"),
    (0x4000_a400, "FDCAN2"),
    (0x4000_a800, "CAN_CCU"),
    (0x4001_0000, "TIM1"),
    (0x4001_0400, "TIM8"),
    (0x4001_1000, "USART1"),
    (0x4001_1400, "USART6"),
    (0x4001_3000, "SPI1"),
    (0x4001_3400, "SPI4"),
    (0x4001_4000, "TIM15"),
    (0x4001_4400, "TIM16"),
    (0x4001_4800, "TIM17"),
    (0x4001_5000, "SPI5"),
    (0x4001_5800, "SAI1"),
    (0x4001_5c00, "SAI2"),
    (0x4001_6000, "SAI3"),
    (0x4001_7000, "DFSDM"),
    (0x4001_7400, "HRTIM_Master"),
    (0x4001_7480, "HRTIM_TIMA"),
    (0x4001_7500, "HRTIM_TIMB"),
    (0x4001_7580, "HRTIM_TIMC"),
    (0x4001_7600, "HRTIM_TIMD"),
    (0x4001_7680, "HRTIM_TIME"),
    (0x4001_7780, "HRTIM_Common"),
    (0x4002_0000, "DMA1"),
    (0x4002_0400, "DMA2"),
    (0x4002_0800, "DMAMUX1"),
    (0x4002_2000, "ADC1"),
    (0x4002_2100, "ADC2"),
    (0x4002_2300, "ADC12_Common"),
    (0x4002_8000, "Ethernet_MAC"),
    (0x4002_8c00, "Ethernet_MTL"),
    (0x4002_9000, "Ethernet_DMA"),
    (0x4004_0000, "OTG1_HS_GLOBAL"),
    (0x4004_0400, "OTG1_HS_HOST"),
    (0x4004_0800, "OTG1_HS_DEVICE"),
    (0x4004_0e00, "OTG1_HS_PWRCLK"),
    (0x4008_0000, "OTG2_HS_GLOBAL"),
    (0x4008_0400, "OTG2_HS_HOST"),
    (0x4008_0800, "OTG2_HS_DEVICE"),
    (0x4008_0e00, "OTG2_HS_PWRCLK"),
    (0x4802_0000, "DCMI"),
    (0x4802_1800, "RNG"),
    (0x4802_2400, "SDMMC2"),
    (0x4802_2800, "DELAY_Block_SDMMC2"),
    (0x4802_3000, "RAMECC2"),
    (0x5000_1000, "LTDC"),
    (0x5000_3000, "WWDG"),
    (0x5100_0000, "AXI"),
    (0x5200_0000, "MDMA"),
    (0x5200_1000, "DMA2D"),
    (0x5200_2000, "Flash"),
    (0x5200_3000, "JPEG"),
    (0x5200_4000, "FMC"),
    (0x5200_5000, "QUADSPI"),
    (0x5200_6000, "DELAY_Block_QUADSPI"),
    (0x5200_7000, "SDMMC1"),
    (0x5200_8000, "DELAY_Block_SDMMC1"),
    (0x5200_9000, "RAMECC1"),
    (0x5800_0000, "EXTI"),
    (0x5800_0400, "SYSCFG"),
    (0x5800_0c00, "LPUART1"),
    (0x5800_1400, "SPI6"),
    (0x5800_1c00, "I2C4"),
    (0x5800_2400, "LPTIM2"),
    (0x5800_2800, "LPTIM3"),
    (0x5800_2c00, "LPTIM4"),
    (0x5800_3000, "LPTIM5"),
    (0x5800_3800, "COMP1"),
    (0x5800_3c00, "VREFBUF"),
    (0x5800_4000, "RTC"),
    (0x5800_4800, "IWDG"),
    (0x5800_5400, "SAI4"),
    (0x5802_0000, "GPIOA"),
    (0x5802_0400, "GPIOB"),
    (0x5802_0800, "GPIOC"),
    (0x5802_0c00, "GPIOD"),
    (0x5802_1000, "GPIOE"),
    (0x5802_1400, "GPIOF"),
    (0x5802_1800, "GPIOG"),
    (0x5802_1c00, "GPIOH"),
    (0x5802_2000, "GPIOI"),
    (0x5802_2400, "GPIOJ"),
    (0x5802_2800, "GPIOK"),
    (0x5802_4400, "RCC"),
    (0x5802_4800, "PWR"),
    (0x5802_4c00, "CRC"),
    (0x5802_5400, "BDMA"),
    (0x5802_5800, "DMAMUX2"),
    (0x5802_6000, "ADC3"),
    (0x5802_6300, "ADC3_Common"),
    (0x5802_6400, "HSEM"),
    (0x5802_7000, "RAMECC3"),
    (0x5c00_1000, "DBGMCU"),
];

pub const H753_BASES: &[(u32, &str)] = &[(0x4802_1000, "CRYP"), (0x4802_1400, "HASH")];
fn block(part: crate::Part, address: u32) -> Option<PeripheralBlock> {
    if part == crate::Part::H753
        && let Some(&(base, name)) = H753_BASES
            .iter()
            .find(|(base, _)| address & !0x3ff == *base)
    {
        return Some(PeripheralBlock { base, name });
    }

    let i = PERIPHERAL_BASES.partition_point(|&(b, _)| b <= address);
    let &(base, name) = PERIPHERAL_BASES.get(i.checked_sub(1)?)?;
    let size = match name {
        "AXI" => 0x100000,
        "LTDC" | "MDMA" | "Flash" => 0x1000,
        "Ethernet_MAC" => 0xc00,
        "Ethernet_MTL" => 0x200,
        "OTG1_HS_PWRCLK" | "OTG2_HS_PWRCLK" => 0x3f200,
        n if n.starts_with("HRTIM_") => 0x80,
        n if n.starts_with("ADC") => 0x100,
        _ => 0x400,
    };
    (address - base < size).then_some(PeripheralBlock { base, name })
}

pub fn unmodelled_slave(address: u32) -> bool {
    unmodelled_block(address).is_some()
}
pub(crate) fn unmodelled_block(address: u32) -> Option<PeripheralBlock> {
    crate::Part::H743.unmodelled_block(address)
}
impl crate::Part {
    pub(crate) fn unmodelled_block(self, address: u32) -> Option<PeripheralBlock> {
        if (0x4004_0000..0x4005_0000).contains(&address)
            || (0x4008_0000..0x4009_0000).contains(&address)
        {
            return None;
        }
        let b = block(self, address)?;
        // A plain register must never shadow a real register or an unsupported operation.
        match b.name {
            "Ethernet_MAC" | "Ethernet_MTL" | "Ethernet_DMA"
                if crate::bus::eth::decode(address).is_some() =>
            {
                None
            }
            "SAI1" | "SAI2" | "SAI3" | "SAI4" | "SPDIFRX" => None,
            "AXI" if crate::axi::decode(address - b.base).is_some() => None,
            "SYSCFG" if !crate::syscfg::implemented((address - b.base) & !3) => Some(b),
            "OPAMP" | "DFSDM" | "COMP1" | "VREFBUF" => None,
            "CRC" | "RTC" | "DAC" | "RAMECC1" | "RAMECC2" | "RAMECC3" | "MDMA" | "LPUART1"
            | "BDMA" | "DMAMUX2" | "DMA1" | "DMA2" | "DMAMUX1" | "FMC" | "QUADSPI" | "CRYP"
            | "HASH" | "RNG" | "EXTI" | "SYSCFG" | "RCC" | "Flash" | "PWR" | "DBGMCU" | "WWDG"
            | "IWDG" => None,
            n if n.starts_with("ADC")
                || n.starts_with("SPI")
                || n.starts_with("I2C")
                || n.starts_with("TIM")
                || n.starts_with("HRTIM_")
                || n.starts_with("LPTIM")
                || n.starts_with("GPIO")
                || n.starts_with("USART")
                || n.starts_with("UART") =>
            {
                None
            }
            _ => Some(b),
        }
    }
}
/// Classify failed transfers only. System ROM, OTP, option bytes and
/// private peripherals remain strict even under lenient MMIO.
pub fn unmodelled_silicon(address: u32) -> bool {
    feature(crate::Part::H743, address).is_some()
}

fn feature(part: crate::Part, address: u32) -> Option<(&'static str, u32)> {
    match address {
        0x1ff0_0000..=0x1fff_ffff => Some(("System memory, OTP or option bytes", 0x1ff0_0000)),
        0xe000_0000..=0xe003_ffff => Some(("Cortex-M7 PPB", 0xe000_0000)),
        _ => crate::memory_map::fmc_external(address)
            .map(|base| ("FMC external memory", base))
            .or_else(|| block(part, address).map(|b| (b.name, b.base))),
    }
}

/// Diagnostic for a system halt after BusError::Unmapped.
pub fn unmodelled_reason(address: u32) -> Option<String> {
    crate::Part::H743.unmodelled_reason(address)
}
impl crate::Part {
    pub fn unmodelled_reason(self, address: u32) -> Option<String> {
        let (name, base) = feature(self, address)?;
        // A narrow transfer to HASH is a precise AHB fault (RM0433 §36.6).
        if name == "CRYP" && mimop_stm32_common::ip::cryp::implemented((address - base) & !3)
            || name == "HASH" && mimop_stm32_common::ip::hash::implemented((address - base) & !3)
        {
            return None;
        }
        Some(format!(
            "unmodelled silicon {name}+{:#x} at {address:#010x}",
            address - base
        ))
    }
}
