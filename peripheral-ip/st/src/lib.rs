//! ST peripheral IP register models and engines shared by STM32 SoC crates.
//! SoC crates own instance identities and capability tables, base addresses, RCC identities,
//! IRQ/DMA request wiring, clocks, and bus decode.
pub mod dma;
pub mod gpio;
pub mod serial;
pub mod tim;
pub mod usart;

/// SoC integration: merge byte lanes with writable bits; callers supply the register's writable mask.
pub fn merge(old: u32, value: u32, byte_mask: u32, writable: u32) -> u32 {
    (old & !(byte_mask & writable)) | (value & byte_mask & writable)
}
