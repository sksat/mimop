//! STM32F411 SoC. One executed instruction is one HCLK tick.
pub mod adc;
pub mod af;
pub mod bus;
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
mod lenient_policy;
#[doc(hidden)]
pub mod lenient_reset_values;
pub mod memory_map;
pub mod nvic;
mod path_counters;
mod poll_ff;
pub mod pwr;
pub mod rcc;
pub mod scs;
pub mod silicon_map;
pub mod sleep;
pub mod snapshot;
pub mod state;
pub mod syscfg;
pub mod system;
pub mod tim;
pub mod usart;

/// SoC integration: merge byte lanes with writable bits; callers supply the register's writable mask.
pub fn merge(old: u32, value: u32, byte_mask: u32, writable: u32) -> u32 {
    (old & !(byte_mask & writable)) | (value & byte_mask & writable)
}
