//! RM0390 Table 1, with SVD names for lenient MMIO diagnostics.
use crate::{Stm32f446, Stm32f446Bus};
use essiun_stm32_mainline::lenient_policy::{PeripheralBlock, SiliconMap};

pub const PERIPHERAL_BASES: &[(u32, &str)] = &[
    (0x40000000, "TIM2"),
    (0x40000400, "TIM3"),
    (0x40000800, "TIM4"),
    (0x40000c00, "TIM5"),
    (0x40001000, "TIM6"),
    (0x40001400, "TIM7"),
    (0x40001800, "TIM12"),
    (0x40001c00, "TIM13"),
    (0x40002000, "TIM14"),
    (0x40002800, "RTC"),
    (0x40002c00, "WWDG"),
    (0x40003000, "IWDG"),
    (0x40003800, "SPI2"),
    (0x40003c00, "SPI3"),
    (0x40004000, "SPDIF_RX"),
    (0x40004400, "USART2"),
    (0x40004800, "USART3"),
    (0x40004c00, "UART4"),
    (0x40005000, "UART5"),
    (0x40005400, "I2C1"),
    (0x40005800, "I2C2"),
    (0x40005c00, "I2C3"),
    (0x40006000, "FMPI2C"),
    (0x40006400, "CAN1"),
    (0x40006800, "CAN2"),
    (0x40006c00, "HDMI_CEC"),
    (0x40007000, "PWR"),
    (0x40007400, "DAC"),
    (0x40010000, "TIM1"),
    (0x40010400, "TIM8"),
    (0x40011000, "USART1"),
    (0x40011400, "USART6"),
    (0x40012000, "ADC1"),
    (0x40012100, "ADC2"),
    (0x40012200, "ADC3"),
    (0x40012300, "C_ADC"),
    (0x40012c00, "SDIO"),
    (0x40013000, "SPI1"),
    (0x40013400, "SPI4"),
    (0x40013800, "SYSCFG"),
    (0x40013c00, "EXTI"),
    (0x40014000, "TIM9"),
    (0x40014400, "TIM10"),
    (0x40014800, "TIM11"),
    (0x40015800, "SAI1"),
    (0x40015c00, "SAI2"),
    (0x40020000, "GPIOA"),
    (0x40020400, "GPIOB"),
    (0x40020800, "GPIOC"),
    (0x40020c00, "GPIOD"),
    (0x40021000, "GPIOE"),
    (0x40021400, "GPIOF"),
    (0x40021800, "GPIOG"),
    (0x40021c00, "GPIOH"),
    (0x40023000, "CRC"),
    (0x40023800, "RCC"),
    (0x40023c00, "FLASH"),
    (0x40024000, "BKPSRAM"),
    (0x40026000, "DMA1"),
    (0x40026400, "DMA2"),
    (0x40040000, "OTG_HS_GLOBAL"),
    (0x40040400, "OTG_HS_HOST"),
    (0x40040800, "OTG_HS_DEVICE"),
    (0x40040e00, "OTG_HS_PWRCLK"),
    (0x50000000, "OTG_FS_GLOBAL"),
    (0x50000400, "OTG_FS_HOST"),
    (0x50000800, "OTG_FS_DEVICE"),
    (0x50000e00, "OTG_FS_PWRCLK"),
    (0x50050000, "DCMI"),
    (0xa0000000, "FMC"),
    (0xa0001000, "QUADSPI"),
    (0xe0042000, "DBG"),
];

impl SiliconMap for Stm32f446 {
    fn unmodelled_block(address: u32) -> Option<PeripheralBlock> {
        if address >= 0xe000_0000 || Stm32f446Bus::is_modelled(address) {
            return None;
        }
        // RM0390 USB FIFO windows are absent from the SVD peripheral list.
        for (base, name) in [(0x4004_1000, "OTG_HS_DFIFO"), (0x5000_1000, "OTG_FS_DFIFO")] {
            if (base..base + 0x3_f000).contains(&address) {
                return Some(PeripheralBlock { base, name });
            }
        }
        // OTG host, device and power blocks nest inside the global aperture.
        PERIPHERAL_BASES.iter().rev().find_map(|&(base, name)| {
            let size = match base {
                0x4004_0000 | 0x5000_0000 => 0x1000,
                0x4004_0e00 | 0x5000_0e00 => 4, // PCGCCTL only
                0xa000_0000 | 0xa000_1000 | 0x4002_4000 => 0x1000,
                0x4001_2000..=0x4001_2300 => 0x100,
                _ => 0x400,
            };
            (base..base + size)
                .contains(&address)
                .then_some(PeripheralBlock { base, name })
        })
    }
    fn unmodelled_slave(address: u32) -> bool {
        Self::unmodelled_block(address).is_some()
    }
}

pub fn unmodelled_slave(address: u32) -> bool {
    Stm32f446::unmodelled_slave(address)
}

pub(crate) fn unmodelled_silicon(address: u32) -> bool {
    // RM0390 Table 4 leaves a gap between OTP and the option bytes.
    unmodelled_slave(address)
        || (0x1fff_0000..0x1fff_7a10).contains(&address)
        || (0x1fff_c000..0x1fff_c010).contains(&address)
        || (0xe000_0000..0xe004_0000).contains(&address)
        || (0xe004_2000..0xe004_2400).contains(&address)
}
