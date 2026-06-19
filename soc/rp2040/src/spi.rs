//! RP2040 SPI peripheral — re-exports ARM PL022 SSP from `peripheral-ip`.
//!
//! The register model is identical to the PL022 IP block; SoC-specific
//! concerns (address routing, APB alias, IRQ/DREQ wiring) are handled in
//! `system.rs`.

pub use essiun_peripheral_ip::pl022::Spi;

/// SPI0 base address on RP2040.
pub const SPI0_BASE: u32 = 0x4003_C000;

/// SPI1 base address on RP2040.
pub const SPI1_BASE: u32 = 0x4004_0000;

/// Size of each SPI register block (4KB).
pub const SPI_SIZE: u32 = 0x1000;
