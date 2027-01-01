//! STM32F411RE address map (RM0383 §2.2).
/// Main flash base.
pub const FLASH_BASE: u32 = 0x0800_0000;
/// Erased main flash capacity.
pub const FLASH_SIZE: u32 = 512 * 1024;
/// BOOT0=0 alias of main flash.
pub const BOOT_ALIAS_BASE: u32 = 0;
/// SRAM base.
pub const SRAM_BASE: u32 = 0x2000_0000;
/// SRAM capacity.
pub const SRAM_SIZE: u32 = 128 * 1024;
/// GPIOA base.
pub const GPIOA_BASE: u32 = 0x4002_0000;
/// GPIOB base.
pub const GPIOB_BASE: u32 = 0x4002_0400;
/// GPIOC base.
pub const GPIOC_BASE: u32 = 0x4002_0800;
/// GPIOD base.
pub const GPIOD_BASE: u32 = 0x4002_0c00;
/// GPIOE base.
pub const GPIOE_BASE: u32 = 0x4002_1000;
/// GPIOH base.
pub const GPIOH_BASE: u32 = 0x4002_1c00;
/// RCC base.
pub const RCC_BASE: u32 = 0x4002_3800;
/// DMA1 base (RM0383 §9.5).
pub const DMA1_BASE: u32 = 0x4002_6000;
/// DMA2 base (RM0383 §9.5).
pub const DMA2_BASE: u32 = 0x4002_6400;
/// SYSCFG base (RM0383 §7.2).
pub const SYSCFG_BASE: u32 = 0x4001_3800;
/// EXTI base (RM0383 §10.3).
pub const EXTI_BASE: u32 = 0x4001_3c00;
/// Flash interface base.
pub const FLASH_INTERFACE_BASE: u32 = 0x4002_3c00;
/// TIM2 base (RM0383 Table 1).
pub const TIM2_BASE: u32 = 0x4000_0000;
/// TIM3 base (RM0383 Table 1).
pub const TIM3_BASE: u32 = 0x4000_0400;
/// TIM4 base (RM0383 Table 1).
pub const TIM4_BASE: u32 = 0x4000_0800;
/// TIM5 base (RM0383 Table 1).
pub const TIM5_BASE: u32 = 0x4000_0c00;
/// PWR base (RM0383 Table 1).
pub const PWR_BASE: u32 = 0x4000_7000;
/// PWR MMIO window size.
pub const PWR_SIZE: u32 = 0x400;
/// TIM1 base (RM0383 Table 1).
pub const TIM1_BASE: u32 = 0x4001_0000;
/// TIM9 base (RM0383 Table 1).
pub const TIM9_BASE: u32 = 0x4001_4000;
/// TIM10 base (RM0383 Table 1).
pub const TIM10_BASE: u32 = 0x4001_4400;
/// TIM11 base (RM0383 Table 1).
pub const TIM11_BASE: u32 = 0x4001_4800;
/// USART2 base.
pub const USART2_BASE: u32 = 0x4000_4400;
/// F446 USART3.
pub const USART3_BASE: u32 = 0x40004800;
/// F446 UART4.
pub const UART4_BASE: u32 = 0x40004c00;
/// F446 UART5.
pub const UART5_BASE: u32 = 0x40005000;
/// USART1 base.
pub const USART1_BASE: u32 = 0x4001_1000;
/// USART6 base.
pub const USART6_BASE: u32 = 0x4001_1400;
/// DBGMCU base.
pub const DBGMCU_BASE: u32 = 0xe004_2000;

/// ADC1 regular register bank.
pub const ADC1_BASE: u32 = 0x4001_2000;
/// ADC common register bank.
pub const ADC_COMMON_BASE: u32 = 0x4001_2300;

/// TIM6 base (RM0390 Table 1).
pub const TIM6_BASE: u32 = 0x40001000;

/// TIM7 base (RM0390 Table 1).
pub const TIM7_BASE: u32 = 0x40001400;

/// TIM8 base (RM0390 Table 1).
pub const TIM8_BASE: u32 = 0x40010400;

/// TIM12 base (RM0390 Table 1).
pub const TIM12_BASE: u32 = 0x40001800;

/// TIM13 base (RM0390 Table 1).
pub const TIM13_BASE: u32 = 0x40001c00;

/// TIM14 base (RM0390 Table 1).
pub const TIM14_BASE: u32 = 0x40002000;
