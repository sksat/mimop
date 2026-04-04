//! RP2350 UART peripheral — re-exports ARM PL011 from `peripheral-ip`.
//!
//! The register model is identical to PL011 r1p5 (same as RP2040).
//! Only the base addresses differ.

pub use essiun_peripheral_ip::pl011::Uart;

/// UART0 base address on RP2350.
pub const UART0_BASE: u32 = 0x4007_0000;

/// UART1 base address on RP2350.
pub const UART1_BASE: u32 = 0x4007_8000;

/// Size of each UART register block (4KB).
pub const UART_SIZE: u32 = 0x1000;
