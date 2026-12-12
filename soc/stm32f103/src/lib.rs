//! STM32F103C8 memory and peripherals (RM0008 Rev 21, DS5319 Table 5).
//! Virtual time advances in HCLK cycles.
pub mod af;
pub mod afio;
pub mod bus;
pub mod dbgmcu;
pub mod exti;
pub mod flash_interface;
pub mod gpio;
pub mod lenient_policy;
#[doc(hidden)]
pub mod lenient_reset_values;
pub mod memory_map;
pub mod rcc;
pub mod silicon_map;
pub mod usart;
pub use essiun_st_ip::merge;
