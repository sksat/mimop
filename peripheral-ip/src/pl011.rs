//! ARM PL011 UART (PrimeCell UART, revision r1p5).
//!
//! Industry-standard UART IP used in RP2040, RP2350, BCM2835-2712,
//! QEMU virt machine, HiSilicon Kirin, Xilinx Zynq, and many others.
//!
//! This module provides a pure register-level model: FIFO state, IRQ status,
//! and DREQ signaling. SoC-specific concerns (base address routing, APB alias
//! RMW, host I/O drain/inject wrappers) belong in the SoC crate.
//!
//! Implemented registers:
//! - UARTDR (0x000): Data register (TX write / RX read)
//! - UARTFR (0x018): Flag register (TXFE, RXFF, TXFF, RXFE, BUSY)
//! - UARTIBRD (0x024): Integer baud rate divisor
//! - UARTFBRD (0x028): Fractional baud rate divisor
//! - UARTLCR_H (0x02C): Line control (word length, FIFO enable, etc.)
//! - UARTCR (0x030): Control register (UARTEN, TXE, RXE)
//! - UARTIMSC (0x038): Interrupt mask
//! - UARTRIS (0x03C): Raw interrupt status
//! - UARTMIS (0x040): Masked interrupt status
//! - UARTICR (0x044): Interrupt clear
use std::collections::VecDeque;

use crate::{DreqSource, InterruptSource, MmioRegisterBlock};

#[derive(Debug, Clone, Default)]
pub struct Uart {
    /// TX FIFO
    tx_fifo: VecDeque<u8>,
    /// RX FIFO
    rx_fifo: VecDeque<u8>,
    /// Control register
    cr: u32,
    /// Line control register
    lcr_h: u32,
    /// Integer baud rate divisor
    ibrd: u32,
    /// Fractional baud rate divisor
    fbrd: u32,
    /// Interrupt mask set/clear
    imsc: u32,
    /// Raw interrupt status
    ris: u32,
}

// Flag register bits
const FR_TXFE: u32 = 1 << 7; // TX FIFO empty
const FR_RXFF: u32 = 1 << 6; // RX FIFO full
const FR_TXFF: u32 = 1 << 5; // TX FIFO full
const FR_RXFE: u32 = 1 << 4; // RX FIFO empty

// Interrupt bits
const INT_TX: u32 = 1 << 5; // TX interrupt
const INT_RX: u32 = 1 << 4; // RX interrupt

const TX_FIFO_SIZE: usize = 32;
const RX_FIFO_SIZE: usize = 32;

impl Uart {
    pub fn new() -> Self {
        Self::default()
    }

    /// Check if UART is enabled.
    pub fn is_enabled(&self) -> bool {
        self.cr & 1 != 0
    }

    /// Check if TX is enabled.
    pub fn is_tx_enabled(&self) -> bool {
        self.cr & (1 << 8) != 0
    }

    /// Check if RX is enabled.
    pub fn is_rx_enabled(&self) -> bool {
        self.cr & (1 << 9) != 0
    }

    /// Check if RX FIFO has data available (for DMA DREQ).
    pub fn rx_available(&self) -> bool {
        !self.rx_fifo.is_empty()
    }

    /// Check if TX FIFO has space available (for DMA DREQ).
    pub fn tx_space_available(&self) -> bool {
        self.tx_fifo.len() < TX_FIFO_SIZE
    }

    /// Read a UART register. `offset` is relative to UART base.
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0x000 => {
                // UARTDR: read from RX FIFO (non-destructive read for register read)
                // Actual FIFO pop happens on read — but we need &mut self for that.
                // This read just peeks; the &mut version is read_dr().
                self.rx_fifo.front().copied().unwrap_or(0) as u32
            }
            0x018 => {
                // UARTFR
                let mut flags = 0u32;
                if self.tx_fifo.is_empty() {
                    flags |= FR_TXFE;
                }
                if self.tx_fifo.len() >= TX_FIFO_SIZE {
                    flags |= FR_TXFF;
                }
                if self.rx_fifo.is_empty() {
                    flags |= FR_RXFE;
                }
                if self.rx_fifo.len() >= RX_FIFO_SIZE {
                    flags |= FR_RXFF;
                }
                flags
            }
            0x024 => self.ibrd,
            0x028 => self.fbrd,
            0x02C => self.lcr_h,
            0x030 => self.cr,
            0x038 => self.imsc,
            0x03C => self.ris,
            0x040 => self.ris & self.imsc, // MIS = RIS & IMSC
            _ => 0,
        }
    }

    /// Read UARTDR, popping from RX FIFO.
    pub fn read_dr(&mut self) -> u32 {
        self.rx_fifo.pop_front().unwrap_or(0) as u32
    }

    /// Write a UART register.
    /// Returns `Some(byte)` if a byte was written to UARTDR (for trace recording).
    pub fn write(&mut self, offset: u32, value: u32) -> Option<u8> {
        match offset {
            0x000 => {
                // UARTDR: write to TX FIFO
                let byte = value as u8;
                if self.tx_fifo.len() < TX_FIFO_SIZE {
                    self.tx_fifo.push_back(byte);
                }
                // Set TX interrupt when data is written
                self.ris |= INT_TX;
                Some(byte)
            }
            0x024 => {
                self.ibrd = value & 0xFFFF;
                None
            }
            0x028 => {
                self.fbrd = value & 0x3F;
                None
            }
            0x02C => {
                self.lcr_h = value & 0xFF;
                None
            }
            0x030 => {
                self.cr = value;
                None
            }
            0x038 => {
                self.imsc = value;
                None
            }
            0x044 => {
                // UARTICR: write-1-to-clear
                self.ris &= !value;
                None
            }
            _ => None,
        }
    }

    /// Drain the TX FIFO, returning all pending bytes.
    pub fn drain_tx(&mut self) -> Vec<u8> {
        self.tx_fifo.drain(..).collect()
    }

    /// Inject a byte into the RX FIFO (for test/replay).
    pub fn inject_rx(&mut self, byte: u8) {
        if self.rx_fifo.len() < RX_FIFO_SIZE {
            self.rx_fifo.push_back(byte);
            self.ris |= INT_RX;
        }
    }

    /// Check if there are masked interrupts pending.
    pub fn has_pending_interrupt(&self) -> bool {
        (self.ris & self.imsc) != 0
    }
}

// --- Trait implementations ---

impl MmioRegisterBlock for Uart {
    fn read_reg(&self, offset: u32) -> u32 {
        self.read(offset)
    }

    fn write_reg(&mut self, offset: u32, value: u32) {
        self.write(offset, value);
    }
}

impl InterruptSource for Uart {
    fn pending_irq_bits(&self) -> u32 {
        self.ris & self.imsc
    }
}

impl DreqSource for Uart {
    fn tx_dreq(&self) -> bool {
        self.tx_space_available()
    }

    fn rx_dreq(&self) -> bool {
        self.rx_available()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state() {
        let uart = Uart::new();
        assert!(!uart.is_enabled());
        // TX FIFO empty, RX FIFO empty
        let fr = uart.read(0x018);
        assert!(fr & FR_TXFE != 0);
        assert!(fr & FR_RXFE != 0);
    }

    #[test]
    fn enable_and_write() {
        let mut uart = Uart::new();
        // Enable UART + TX
        uart.write(0x030, 1 | (1 << 8));
        assert!(uart.is_enabled());
        assert!(uart.is_tx_enabled());

        // Write a byte
        let result = uart.write(0x000, b'A' as u32);
        assert_eq!(result, Some(b'A'));

        // TX FIFO not empty anymore
        let fr = uart.read(0x018);
        assert!(fr & FR_TXFE == 0);

        // Drain
        let bytes = uart.drain_tx();
        assert_eq!(bytes, vec![b'A']);

        // TX FIFO empty again
        let fr = uart.read(0x018);
        assert!(fr & FR_TXFE != 0);
    }

    #[test]
    fn rx_injection() {
        let mut uart = Uart::new();
        uart.write(0x030, 1 | (1 << 9)); // enable + RX

        // RX FIFO empty
        assert!(uart.read(0x018) & FR_RXFE != 0);

        // Inject
        uart.inject_rx(b'X');
        assert!(uart.read(0x018) & FR_RXFE == 0);

        // Read
        let byte = uart.read_dr();
        assert_eq!(byte, b'X' as u32);
        assert!(uart.read(0x018) & FR_RXFE != 0);
    }

    #[test]
    fn interrupt_mask() {
        let mut uart = Uart::new();
        uart.write(0x030, 1 | (1 << 8));
        uart.write(0x038, INT_TX); // enable TX interrupt
        uart.write(0x000, b'A' as u32);
        assert!(uart.has_pending_interrupt());
        assert_eq!(uart.read(0x040), INT_TX); // MIS

        // Clear interrupt
        uart.write(0x044, INT_TX);
        assert!(!uart.has_pending_interrupt());
    }

    #[test]
    fn rx_interrupt() {
        let mut uart = Uart::new();
        uart.write(0x038, INT_RX);
        uart.inject_rx(b'Z');
        assert!(uart.has_pending_interrupt());
        assert_eq!(uart.read(0x040), INT_RX);
    }

    #[test]
    fn baud_rate_registers() {
        let mut uart = Uart::new();
        uart.write(0x024, 67); // IBRD
        uart.write(0x028, 52); // FBRD
        assert_eq!(uart.read(0x024), 67);
        assert_eq!(uart.read(0x028), 52);
    }

    // --- Trait-based tests ---

    #[test]
    fn mmio_trait_read_write() {
        let mut uart = Uart::new();
        uart.write_reg(0x030, 1 | (1 << 8)); // enable
        uart.write_reg(0x000, b'H' as u32); // write via trait
        assert_eq!(uart.read_reg(0x018) & FR_TXFE, 0); // not empty
    }

    #[test]
    fn interrupt_source_trait() {
        let mut uart = Uart::new();
        assert_eq!(uart.pending_irq_bits(), 0);
        uart.write(0x038, INT_TX | INT_RX); // mask both
        uart.write(0x000, b'A' as u32); // triggers TX
        assert_eq!(uart.pending_irq_bits(), INT_TX);
        uart.inject_rx(b'B'); // triggers RX
        assert_eq!(uart.pending_irq_bits(), INT_TX | INT_RX);
    }

    #[test]
    fn dreq_source_trait() {
        let mut uart = Uart::new();
        assert!(uart.tx_dreq()); // TX FIFO empty = space available
        assert!(!uart.rx_dreq()); // RX FIFO empty = no data

        uart.inject_rx(b'X');
        assert!(uart.rx_dreq()); // now has data
    }
}
