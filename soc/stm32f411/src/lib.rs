//! STM32F411 peripherals and memory bus, without a CPU. One tick is one HCLK cycle.
pub mod bus;
pub mod dbgmcu;
pub mod flash_interface;
pub mod gpio;
pub mod memory_map;
pub mod rcc;
pub mod usart;

/// Merge writable register bits selected by byte lanes; reserved bits retain their old value.
pub(crate) fn merge(old: u32, value: u32, byte_mask: u32, writable: u32) -> u32 {
    (old & !(byte_mask & writable)) | (value & byte_mask & writable)
}
