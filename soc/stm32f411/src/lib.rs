//! STM32F4 SoC implementation and concrete STM32F411 aliases.
//! Implement [`chip::F4Chip`] to select the silicon tables for [`system::Stm32f4System`].
//! One executed instruction is one HCLK tick.
pub mod adc;
pub mod af;
pub mod bus;
pub mod chip;
pub mod cpu;
pub mod cpu_bus;
pub mod dbgmcu;
pub mod dma;
pub mod dma_map;
pub mod elf;
pub(crate) mod exception;
pub mod exti;
pub mod flash_interface;
pub mod gpio;
pub mod i2c;
mod lenient_policy;
#[doc(hidden)]
pub mod lenient_reset_values;
pub mod memory_map;
pub mod nvic;
mod poll_ff;
pub mod pwr;
pub mod rcc;
pub mod scs;
pub mod silicon_map;
pub mod sleep;
pub mod snapshot;
pub mod spi;
pub mod state;
pub mod syscfg;
pub mod system;
pub mod tim;
pub mod usart;

pub use essiun_st_ip::merge;
