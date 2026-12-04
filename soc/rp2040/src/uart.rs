//! RP2040 UART peripheral — re-exports ARM PL011 from `peripheral-ip`.
//!
//! The register model is identical to the PL011 IP block; SoC-specific
//! concerns (address routing, APB alias) are handled in `system.rs`.

pub use essiun_peripheral_ip::pl011::Uart;

/// UART0 base address on RP2040.
pub const UART0_BASE: u32 = 0x4003_4000;

/// UART1 base address on RP2040.
pub const UART1_BASE: u32 = 0x4003_8000;

/// Size of each UART register block (4KB).
pub const UART_SIZE: u32 = 0x1000;

/// Settle wire events before the NVIC samples the PL011 interrupt lines.
pub fn step_wire(uart: &mut Uart, now: u64) {
    uart.commit_due_rx(now);
    uart.commit_due_tx(now);
    uart.commit_due_rt(now);
}
