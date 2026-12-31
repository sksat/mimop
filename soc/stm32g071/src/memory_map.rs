//! STM32G071 address windows from the pinned SVD and RM0444 memory map.
pub const FLASH_BASE: u32 = 0x0800_0000;
pub const FLASH_SIZE: usize = 128 * 1024;
pub const SRAM_BASE: u32 = 0x2000_0000;
pub const SRAM_SIZE: usize = 36 * 1024;
pub const RCC_BASE: u32 = 0x4002_1000;
pub const FLASH_IF_BASE: u32 = 0x4002_2000;
pub const EXTI_BASE: u32 = 0x4002_1800;
pub const DMA1_BASE: u32 = 0x4002_0000;
pub const DMAMUX_BASE: u32 = 0x4002_0800;
pub const PWR_BASE: u32 = 0x4000_7000;
pub const SYSCFG_BASE: u32 = 0x4001_0000;
pub const USART1_BASE: u32 = 0x4001_3800;
pub const ADC_BASE: u32 = 0x4001_2400;
pub const TIM1_BASE: u32 = 0x4001_2c00;
pub const TIM2_BASE: u32 = 0x4000_0000;
pub const TIM3_BASE: u32 = 0x4000_0400;
pub const TIM6_BASE: u32 = 0x4000_1000;
pub const TIM7_BASE: u32 = 0x4000_1400;
pub const TIM14_BASE: u32 = 0x4000_2000;
pub const TIM15_BASE: u32 = 0x4001_4000;
pub const TIM16_BASE: u32 = 0x4001_4400;
pub const TIM17_BASE: u32 = 0x4001_4800;
pub const USART2_BASE: u32 = 0x4000_4400;
pub const USART3_BASE: u32 = 0x4000_4800;
pub const USART4_BASE: u32 = 0x4000_4c00;
pub const LPUART1_BASE: u32 = 0x4000_8000;
pub const DBGMCU_BASE: u32 = 0x4001_5800;
pub const GPIOA_BASE: u32 = 0x5000_0000;
pub const GPIOB_BASE: u32 = 0x5000_0400;
pub const GPIOC_BASE: u32 = 0x5000_0800;
pub const GPIOD_BASE: u32 = 0x5000_0c00;
pub const GPIOF_BASE: u32 = 0x5000_1400;

pub const SPI1_BASE: u32 = 0x4001_3000;
pub const IRQ_SPI1: u8 = 25;
pub const SPI2_BASE: u32 = 0x4000_3800;
pub const IRQ_SPI2: u8 = 26;
pub const I2C1_BASE: u32 = 0x4000_5400;
pub const IRQ_I2C1: u8 = 23;
pub const I2C2_BASE: u32 = 0x4000_5800;
pub const IRQ_I2C2: u8 = 24;
pub const MODELLED: &[(&str, u32)] = &[
    ("USART3", USART3_BASE),
    ("USART4", USART4_BASE),
    ("SPI1", SPI1_BASE),
    ("SPI2", SPI2_BASE),
    ("I2C1", I2C1_BASE),
    ("I2C2", I2C2_BASE),
    ("ADC", ADC_BASE),
    ("TIM1", TIM1_BASE),
    ("TIM2", TIM2_BASE),
    ("TIM3", TIM3_BASE),
    ("TIM6", TIM6_BASE),
    ("TIM7", TIM7_BASE),
    ("TIM14", TIM14_BASE),
    ("TIM15", TIM15_BASE),
    ("TIM16", TIM16_BASE),
    ("TIM17", TIM17_BASE),
    ("RCC", RCC_BASE),
    ("FLASH", FLASH_IF_BASE),
    ("DMA1", DMA1_BASE),
    ("DMAMUX", DMAMUX_BASE),
    ("PWR", PWR_BASE),
    ("SYSCFG", SYSCFG_BASE),
    ("USART1", USART1_BASE),
    ("USART2", USART2_BASE),
    ("LPUART", LPUART1_BASE),
    ("DBG", DBGMCU_BASE),
    ("GPIOA", GPIOA_BASE),
    ("GPIOB", GPIOB_BASE),
    ("GPIOC", GPIOC_BASE),
    ("GPIOD", GPIOD_BASE),
    ("GPIOF", GPIOF_BASE),
    ("CRC", 0x4002_3000),
    ("TAMP", 0x4000_b000),
    ("RTC", 0x4000_2800),
    ("IWDG", 0x4000_3000),
    ("WWDG", 0x4000_2c00),
    ("EXTI", EXTI_BASE),
];

pub const UNIMPLEMENTED: &[(&str, u32)] = &[
    ("COMP", 0x4001_0200),
    ("UCPD1", 0x4000_a000),
    ("UCPD2", 0x4000_a400),
    ("LPTIM1", 0x4000_7c00),
    ("LPTIM2", 0x4000_9400),
    ("HDMI_CEC", 0x4000_7800),
    ("DAC", 0x4000_7400),
    ("VREFBUF", 0x4001_0030),
];

pub const IRQ_FLASH: u8 = 3;
pub const IRQ_RCC: u8 = 4;
pub const IRQ_EXTI0_1: u8 = 5;
pub const IRQ_EXTI2_3: u8 = 6;
pub const IRQ_EXTI4_15: u8 = 7;
pub const IRQ_DMA1_CH1: u8 = 9;
pub const IRQ_DMA1_CH2_3: u8 = 10;
pub const IRQ_DMA1_CH4_7: u8 = 11;
pub const IRQ_USART1: u8 = 27;
pub const IRQ_TIM1_BRK_UP_TRG_COM: u8 = 13;
pub const IRQ_TIM1_CC: u8 = 14;
pub const IRQ_USART2: u8 = 28;
pub const IRQ_USART3_4_LPUART1: u8 = 29;
