//! ATmega328P USART0 (TX only for Phase 2).
//!
//! I/O register addresses (data memory):
//! - UCSR0A: 0xC0 (status)
//! - UCSR0B: 0xC1 (control B)
//! - UCSR0C: 0xC2 (control C)
//! - UBRR0L: 0xC4 (baud rate low)
//! - UBRR0H: 0xC5 (baud rate high)
//! - UDR0:   0xC6 (data register)

// UCSR0A bit positions
const UDRE0: u8 = 5; // Data Register Empty
const TXC0: u8 = 6; // Transmit Complete
// RXC0 (bit 7): Receive Complete — will be used in Phase AVR-5

/// USART0 peripheral.
#[derive(Debug, Clone)]
pub struct AvrUsart {
    ucsr0a: u8,
    ucsr0b: u8,
    ucsr0c: u8,
    ubrr0: u16,
    tx_buffer: Vec<u8>,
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
        }
    }
}

impl AvrUsart {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handle I/O register read. Returns Some if address is handled.
    pub fn io_read(&self, addr: u32) -> Option<u8> {
        match addr {
            0xC0 => Some(self.ucsr0a),
            0xC1 => Some(self.ucsr0b),
            0xC2 => Some(self.ucsr0c),
            0xC4 => Some(self.ubrr0 as u8),
            0xC5 => Some((self.ubrr0 >> 8) as u8 & 0x0F),
            0xC6 => Some(0), // UDR0 read (RX not implemented)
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
                self.ucsr0b = value;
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
        // TXEN0 not set
        usart.io_write(0xC6, b'X');
        assert!(usart.drain_tx().is_empty());
    }

    #[test]
    fn txc_write_1_to_clear() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 0x08); // TXEN0
        usart.io_write(0xC6, b'A'); // TX → sets TXC0
        assert!(usart.ucsr0a & (1 << TXC0) != 0);
        usart.io_write(0xC0, 1 << TXC0); // Clear TXC0
        assert!(usart.ucsr0a & (1 << TXC0) == 0);
    }

    #[test]
    fn baud_rate_register() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC4, 0x67); // UBRR0L = 103
        usart.io_write(0xC5, 0x00); // UBRR0H = 0
        assert_eq!(usart.io_read(0xC4), Some(0x67));
        assert_eq!(usart.io_read(0xC5), Some(0x00));
    }
}
