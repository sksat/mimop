//! Industry-standard peripheral IP block models.
//!
//! This crate provides register-level emulation of widely-used semiconductor IP
//! blocks shared across multiple SoC families (RP2040, RP2350, BCM2835, etc.).
//!
//! Each IP block is a pure model: register state, internal FIFOs, IRQ/DREQ status.
//! SoC-specific glue (address routing, host I/O like `drain_tx`/`inject_rx`,
//! APB alias RMW) is NOT included — that belongs in the SoC crate.

pub mod bus_wiring;
pub mod dw_apb_i2c;
pub mod dw_apb_ssi;
pub mod ethernet;
pub mod i2c_bus;
pub mod i2c_device;
pub mod pl011;
pub mod pl022;
pub mod spi_device;
pub mod spi_nor;
pub mod usb_host;

/// MMIO register block interface. All MMIO peripherals implement this.
pub trait MmioRegisterBlock {
    /// Read a 32-bit register at the given offset from the peripheral base.
    fn read_reg(&self, offset: u32) -> u32;

    /// Write a 32-bit value to a register at the given offset.
    fn write_reg(&mut self, offset: u32, value: u32);
}

/// Interrupt source interface. Returns a bitmask of pending IRQ lines.
pub trait InterruptSource {
    /// Pending IRQ bits (masked: raw & mask). Bit layout is IP-specific.
    fn pending_irq_bits(&self) -> u32;
}

/// DMA request source interface.
pub trait DreqSource {
    /// TX FIFO has space — DMA can write.
    fn tx_dreq(&self) -> bool;

    /// RX FIFO has data — DMA can read.
    fn rx_dreq(&self) -> bool;
}

pub mod st7789;
