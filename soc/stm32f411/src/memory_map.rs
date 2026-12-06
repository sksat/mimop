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
/// SYSCFG base (RM0383 §7.2).
pub const SYSCFG_BASE: u32 = 0x4001_3800;
/// EXTI base (RM0383 §10.3).
pub const EXTI_BASE: u32 = 0x4001_3c00;
/// Flash interface base.
pub const FLASH_INTERFACE_BASE: u32 = 0x4002_3c00;
/// USART2 base.
pub const USART2_BASE: u32 = 0x4000_4400;
/// USART1 base.
pub const USART1_BASE: u32 = 0x4001_1000;
/// USART6 base.
pub const USART6_BASE: u32 = 0x4001_1400;
/// DBGMCU base.
pub const DBGMCU_BASE: u32 = 0xe004_2000;
