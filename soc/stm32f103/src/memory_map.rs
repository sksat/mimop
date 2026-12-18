//! STM32F103C8 (RM0008 Rev 21 §3.3 Table 3, DS5319 Table 2).
//! Both flash windows end at 64 KiB and SRAM ends at 20 KiB.
//! Beyond these limits strict accesses return BusError::Unmapped.
/// Main flash base.
pub const FLASH_BASE: u32 = 0x0800_0000;
/// Erased main flash capacity.
pub const FLASH_SIZE: u32 = 64 * 1024;
/// BOOT0=0 alias of main flash.
pub const BOOT_ALIAS_BASE: u32 = 0;
/// SRAM base.
pub const SRAM_BASE: u32 = 0x2000_0000;
/// SRAM capacity.
pub const SRAM_SIZE: u32 = 20 * 1024;
/// USART2 register bank.
pub const USART2_BASE: u32 = 0x4000_4400;
/// USART3 register bank.
pub const USART3_BASE: u32 = 0x4000_4800;
/// Power control register bank.
pub const PWR_BASE: u32 = 0x4000_7000;
/// AFIO register bank.
pub const AFIO_BASE: u32 = 0x4001_0000;
/// EXTI register bank.
pub const EXTI_BASE: u32 = 0x4001_0400;
/// GPIOA register bank.
pub const GPIOA_BASE: u32 = 0x4001_0800;
/// GPIOB register bank.
pub const GPIOB_BASE: u32 = 0x4001_0c00;
/// GPIOC register bank.
pub const GPIOC_BASE: u32 = 0x4001_1000;
/// GPIOD register bank.
pub const GPIOD_BASE: u32 = 0x4001_1400;
/// GPIOE register bank.
pub const GPIOE_BASE: u32 = 0x4001_1800;
/// USART1 register bank.
pub const USART1_BASE: u32 = 0x4001_3800;
/// RCC register bank.
pub const RCC_BASE: u32 = 0x4002_1000;
/// FLASH register bank.
pub const FLASH_INTERFACE_BASE: u32 = 0x4002_2000;
/// DBG register bank.
pub const DBGMCU_BASE: u32 = 0xe004_2000;
pub const ADC1_BASE: u32 = 0x4001_2400;
pub const ADC2_BASE: u32 = 0x4001_2800;
pub const TIM1_BASE: u32 = 0x4001_2c00;
pub const TIM2_BASE: u32 = 0x4000_0000;
pub const TIM3_BASE: u32 = 0x4000_0400;
pub const TIM4_BASE: u32 = 0x4000_0800;
pub const DMA1_BASE: u32 = 0x4002_0000;
pub const SPI1_BASE: u32 = 0x4001_3000;
pub const SPI2_BASE: u32 = 0x4000_3800;
pub const I2C1_BASE: u32 = 0x4000_5400;
pub const I2C2_BASE: u32 = 0x4000_5800;
