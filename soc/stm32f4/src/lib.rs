//! STM32F4 SoC implementation for STM32F411 and STM32F446.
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
pub mod f411;
pub mod f446;
pub mod flash_interface;
pub mod gpio;
pub mod i2c;
pub mod memory_map;
pub mod nucleo;
mod poll_ff;
pub mod pwr;
pub mod rcc;
pub mod scs;
pub mod sleep;
pub mod snapshot;
pub mod spi;
pub mod state;
pub mod syscfg;
pub mod system;
pub mod tim;
pub mod usart;

pub use mimop_stm32_common::ip::merge;
pub use nucleo::{Nucleo64F4 as Board, NucleoProfile as Wiring};
