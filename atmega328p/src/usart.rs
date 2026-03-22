//! ATmega328P USART0 (TX + RX).
//!
//! I/O register addresses (data memory):
//! - UCSR0A: 0xC0 (status)
//! - UCSR0B: 0xC1 (control B)
//! - UCSR0C: 0xC2 (control C)
//! - UBRR0L: 0xC4 (baud rate low)
//! - UBRR0H: 0xC5 (baud rate high)
//! - UDR0:   0xC6 (data register — separate TX/RX at the same address)

use std::collections::VecDeque;

// UCSR0A bit positions
const UDRE0: u8 = 5; // Data Register Empty
const TXC0: u8 = 6; // Transmit Complete
const RXC0: u8 = 7; // Receive Complete

// UCSR0B bit positions
const RXEN0: u8 = 4; // Receiver Enable
const RXCIE0: u8 = 7; // RX Complete Interrupt Enable

/// USART0 RX interrupt vector (0-indexed).
pub const USART_RX_VECT: u32 = 18;

/// USART0 peripheral.
#[derive(Debug, Clone)]
pub struct AvrUsart {
    ucsr0a: u8,
    ucsr0b: u8,
    ucsr0c: u8,
    ubrr0: u16,
    tx_buffer: Vec<u8>,
    rx_buffer: VecDeque<u8>,
    /// The byte most recently popped from rx_buffer (for UDR0 reads via bus snapshot).
    rx_data: u8,
}

impl Default for AvrUsart {
    fn default() -> Self {
        Self {
            // UDRE0 starts set (transmit buffer ready)
            ucsr0a: 1 << UDRE0,
            ucsr0b: 0,
            // Default: async, no parity, 1 stop bit, 8-bit
            ucsr0c: 0x06,
            ubrr0: 0,
            tx_buffer: Vec::new(),
            rx_buffer: VecDeque::new(),
            rx_data: 0,
        }
    }
}

impl AvrUsart {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inject a received byte into the RX buffer (called from outside the SoC).
    /// Sets RXC0 flag. Ignored if RXEN0 is not set.
    pub fn inject_rx(&mut self, byte: u8) {
        if self.ucsr0b & (1 << RXEN0) == 0 {
            return;
        }
        self.rx_buffer.push_back(byte);
        self.ucsr0a |= 1 << RXC0;
    }

    /// Consume the front of the RX buffer (called when firmware reads UDR0).
    /// Updates rx_data and clears RXC0 if buffer becomes empty.
    pub fn consume_rx(&mut self) {
        if let Some(byte) = self.rx_buffer.pop_front() {
            self.rx_data = byte;
        }
        if self.rx_buffer.is_empty() {
            self.ucsr0a &= !(1 << RXC0);
        }
    }

    /// Check if a USART RX interrupt is pending (RXC0 && RXCIE0).
    pub fn rx_irq_pending(&self) -> bool {
        self.ucsr0a & (1 << RXC0) != 0 && self.ucsr0b & (1 << RXCIE0) != 0
    }

    /// Handle I/O register read. Returns Some if address is handled.
    pub fn io_read(&self, addr: u32) -> Option<u8> {
        match addr {
            0xC0 => Some(self.ucsr0a),
            0xC1 => Some(self.ucsr0b),
            0xC2 => Some(self.ucsr0c),
            0xC4 => Some(self.ubrr0 as u8),
            0xC5 => Some((self.ubrr0 >> 8) as u8 & 0x0F),
            0xC6 => Some(self.rx_buffer.front().copied().unwrap_or(self.rx_data)),
            _ => None,
        }
    }

    /// Handle I/O register write. Returns true if address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0xC0 => {
                // UCSR0A writable bits:
                // - TXC0 (bit 6): write-1-to-clear
                // - U2X0 (bit 1): double speed mode
                // - MPCM0 (bit 0): multi-processor communication mode
                if value & (1 << TXC0) != 0 {
                    self.ucsr0a &= !(1 << TXC0);
                }
                // Preserve writable control bits (U2X0, MPCM0)
                const WRITABLE_MASK: u8 = 0x03; // bits 1:0
                self.ucsr0a = (self.ucsr0a & !WRITABLE_MASK) | (value & WRITABLE_MASK);
                true
            }
            0xC1 => {
                let old = self.ucsr0b;
                self.ucsr0b = value;
                // If RXEN0 was just cleared, flush RX buffer and clear RXC0
                if old & (1 << RXEN0) != 0 && value & (1 << RXEN0) == 0 {
                    self.rx_buffer.clear();
                    self.ucsr0a &= !(1 << RXC0);
                }
                true
            }
            0xC2 => {
                self.ucsr0c = value;
                true
            }
            0xC4 => {
                self.ubrr0 = (self.ubrr0 & 0x0F00) | value as u16;
                true
            }
            0xC5 => {
                self.ubrr0 = (self.ubrr0 & 0x00FF) | ((value as u16 & 0x0F) << 8);
                true
            }
            0xC6 => {
                // UDR0 write: transmit byte
                let txen = self.ucsr0b & (1 << 3) != 0; // TXEN0 = bit 3
                if txen {
                    self.tx_buffer.push(value);
                    // Set TXC0 (transmit complete) and UDRE0 (buffer ready)
                    self.ucsr0a |= (1 << TXC0) | (1 << UDRE0);
                }
                true
            }
            _ => false,
        }
    }

    /// Drain TX buffer, returning accumulated bytes.
    pub fn drain_tx(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.tx_buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_udre_set() {
        let usart = AvrUsart::new();
        assert!(usart.ucsr0a & (1 << UDRE0) != 0);
    }

    #[test]
    fn tx_write_when_enabled() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 0x08); // TXEN0
        usart.io_write(0xC6, b'H');
        usart.io_write(0xC6, b'i');
        let tx = usart.drain_tx();
        assert_eq!(tx, b"Hi");
    }

    #[test]
    fn tx_write_when_disabled() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC6, b'X');
        assert!(usart.drain_tx().is_empty());
    }

    #[test]
    fn txc_write_1_to_clear() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 0x08); // TXEN0
        usart.io_write(0xC6, b'A');
        assert!(usart.ucsr0a & (1 << TXC0) != 0);
        usart.io_write(0xC0, 1 << TXC0);
        assert!(usart.ucsr0a & (1 << TXC0) == 0);
    }

    #[test]
    fn baud_rate_register() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC4, 0x67);
        usart.io_write(0xC5, 0x00);
        assert_eq!(usart.io_read(0xC4), Some(0x67));
        assert_eq!(usart.io_read(0xC5), Some(0x00));
    }

    // === RX tests ===

    #[test]
    fn inject_rx_sets_rxc0() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << RXEN0); // Enable receiver
        usart.inject_rx(b'A');
        assert!(usart.ucsr0a & (1 << RXC0) != 0, "RXC0 should be set");
    }

    #[test]
    fn inject_rx_ignored_when_rxen_clear() {
        let mut usart = AvrUsart::new();
        // RXEN0 not set
        usart.inject_rx(b'A');
        assert_eq!(usart.ucsr0a & (1 << RXC0), 0, "RXC0 should not be set");
    }

    #[test]
    fn consume_rx_returns_byte() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << RXEN0);
        usart.inject_rx(b'X');
        usart.consume_rx();
        assert_eq!(usart.rx_data, b'X');
        assert_eq!(usart.io_read(0xC6), Some(b'X'));
    }

    #[test]
    fn consume_rx_clears_rxc0_when_empty() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << RXEN0);
        usart.inject_rx(b'A');
        assert!(usart.ucsr0a & (1 << RXC0) != 0);
        usart.consume_rx();
        assert_eq!(
            usart.ucsr0a & (1 << RXC0),
            0,
            "RXC0 should clear when buffer empty"
        );
    }

    #[test]
    fn consume_rx_keeps_rxc0_when_more_data() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << RXEN0);
        usart.inject_rx(b'A');
        usart.inject_rx(b'B');
        usart.consume_rx();
        assert_eq!(usart.rx_data, b'A');
        assert!(
            usart.ucsr0a & (1 << RXC0) != 0,
            "RXC0 should stay set with data remaining"
        );
        usart.consume_rx();
        assert_eq!(usart.rx_data, b'B');
        assert_eq!(usart.ucsr0a & (1 << RXC0), 0);
    }

    #[test]
    fn disable_rxen_flushes_buffer() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << RXEN0);
        usart.inject_rx(b'A');
        // Disable RXEN0
        usart.io_write(0xC1, 0);
        assert_eq!(
            usart.ucsr0a & (1 << RXC0),
            0,
            "RXC0 should clear on RXEN0 disable"
        );
    }

    #[test]
    fn rx_irq_pending_when_rxcie_and_rxc0() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, (1 << RXEN0) | (1 << RXCIE0));
        usart.inject_rx(b'Z');
        assert!(usart.rx_irq_pending());
    }

    #[test]
    fn rx_irq_not_pending_without_rxcie() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << RXEN0); // RXCIE0 not set
        usart.inject_rx(b'Z');
        assert!(!usart.rx_irq_pending());
    }
}
