//! ST peripheral IP register models and engines shared by STM32 SoC crates.
//! SPI v1 serves F1/F4, SPI v2 serves G0/L4, and SPI v3 serves H743.
//! I2C v1 serves F1/F4 and I2C v2 serves G0/L4 in seven-bit master mode.
//! USART v1 serves F1/F4; USART v2 serves G0 and L4 USART and LPUART instances.
//! Stream DMA (`dma`) and channel DMA (`dma_channel`) have separate engines;
//! `dma_cselr` and `dmamux` model request selection independently of both.
//! SoC crates own instance identities and capability tables, base addresses, RCC identities,
//! IRQ/DMA request wiring, clocks, and bus decode.
pub mod cryp;
mod crypto;
pub mod dma;
pub mod dma_channel;
pub mod dma_cselr;
pub mod dmamux;
pub mod eth;
pub mod gpio;
pub mod gpio_f1;
pub mod hash;
pub mod i2c;
pub mod i2c_v2;
pub mod quadspi;
pub mod serial;
pub mod spi;
pub mod spi_cs;
pub mod spi_v2;
pub mod spi_v3;
pub mod tim;
pub mod usart;
pub mod usart_v2;

/// SoC integration: merge byte lanes with writable bits; callers supply the register's writable mask.
pub fn merge(old: u32, value: u32, byte_mask: u32, writable: u32) -> u32 {
    (old & !(byte_mask & writable)) | (value & byte_mask & writable)
}
