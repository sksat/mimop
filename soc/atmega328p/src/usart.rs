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
const MPCM0: u8 = 0; // Multi-processor Communication Mode
const U2X0: u8 = 1; // Double USART Transmission Speed
const UPE0: u8 = 2; // USART Parity Error (read-only)
const DOR0: u8 = 3; // Data OverRun (read-only)
const FE0: u8 = 4; // Frame Error (read-only)
const UDRE0: u8 = 5; // Data Register Empty
const TXC0: u8 = 6; // Transmit Complete
const RXC0: u8 = 7; // Receive Complete

// UCSR0B bit positions
const TXEN0: u8 = 3; // Transmitter Enable
const RXEN0: u8 = 4; // Receiver Enable
const RXCIE0: u8 = 7; // RX Complete Interrupt Enable

/// USART0 RX interrupt vector (0-indexed).
pub const USART_RX_VECT: u32 = 18;

/// Number of unread frames the receive buffer can hold before a data overrun.
///
/// The ATmega328P receiver has a two-level FIFO (datasheet §24.8): at most two
/// completed frames can wait in the buffer to be read out of UDR0. The receive
/// shift register is *not* an additional readable slot — it only assembles the
/// frame currently on the wire. DOR0 is set when a new frame is fully received
/// (the shift register would move into the buffer) while two unread frames are
/// already buffered; that third frame is then lost. We model this as a
/// fixed-capacity buffer of 2 frames: a frame completing when 2 are pending sets
/// DOR0 and is discarded.
const RX_FIFO_CAPACITY: usize = 2;

/// One UART data frame, used to express RX error flags for an injected byte.
///
/// Mirrors the per-frame status bits the hardware latches into UCSR0A alongside
/// each received byte (FE0/UPE0). DOR0 is owned by the receiver, not the frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RxFrame {
    pub byte: u8,
    /// Frame error (missing stop bit).
    pub frame_error: bool,
    /// Parity error.
    pub parity_error: bool,
}

impl RxFrame {
    /// A normal, error-free frame.
    pub fn ok(byte: u8) -> Self {
        Self {
            byte,
            frame_error: false,
            parity_error: false,
        }
    }
}

/// USART0 peripheral.
#[derive(Debug, Clone)]
pub struct AvrUsart {
    ucsr0a: u8,
    ucsr0b: u8,
    ucsr0c: u8,
    ubrr0: u16,
    tx_buffer: Vec<u8>,
    /// Receive FIFO. The front frame is the one currently visible at UDR0.
    rx_buffer: VecDeque<RxFrame>,
    /// The frame most recently popped from rx_buffer (for UDR0 reads via bus snapshot).
    rx_data: RxFrame,
    /// Bytes that have been injected on the wire but not yet fully clocked in.
    /// Each entry counts down `cycles_left` system clocks before it is committed
    /// to `rx_buffer`. This models baud-rate-dependent receive timing.
    rx_pending: VecDeque<PendingRx>,
}

/// A frame in flight on the RX wire, delivered after `cycles_left` system clocks.
#[derive(Debug, Clone, Copy)]
struct PendingRx {
    frame: RxFrame,
    cycles_left: u64,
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
            rx_data: RxFrame::default(),
            rx_pending: VecDeque::new(),
        }
    }
}

impl AvrUsart {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inject a received byte into the RX buffer immediately (no wire delay).
    ///
    /// Sets RXC0. Ignored if RXEN0 is not set. If the receive FIFO is already
    /// full, the byte is discarded and DOR0 (data overrun) is set, matching the
    /// hardware behavior where the shift register cannot move into the FIFO.
    ///
    /// This is the simple, deterministic injection path used by the board/CLI
    /// and by tests that do not care about baud-rate timing.
    pub fn inject_rx(&mut self, byte: u8) {
        self.commit_rx(RxFrame::ok(byte));
    }

    /// Inject a frame (byte + FE0/UPE0 error flags) immediately.
    pub fn inject_rx_frame(&mut self, frame: RxFrame) {
        self.commit_rx(frame);
    }

    /// Inject a received byte that arrives after one full frame time at the
    /// currently configured baud rate (UBRR0/U2X0/frame format).
    ///
    /// The byte is held in flight and committed to the RX FIFO by [`tick`] once
    /// `frame_cycles()` system clocks have elapsed. This models baud-rate
    /// dependent receive timing in virtual time. Ignored if RXEN0 is not set.
    ///
    /// [`tick`]: AvrUsart::tick
    pub fn inject_rx_after_frame(&mut self, byte: u8) {
        self.inject_rx_frame_after(RxFrame::ok(byte));
    }

    /// Like [`inject_rx_after_frame`] but with explicit frame error flags.
    ///
    /// [`inject_rx_after_frame`]: AvrUsart::inject_rx_after_frame
    pub fn inject_rx_frame_after(&mut self, frame: RxFrame) {
        if self.ucsr0b & (1 << RXEN0) == 0 {
            return;
        }
        self.rx_pending.push_back(PendingRx {
            frame,
            cycles_left: self.frame_cycles(),
        });
    }

    /// Commit a frame to the RX FIFO, applying overrun semantics.
    fn commit_rx(&mut self, frame: RxFrame) {
        if self.ucsr0b & (1 << RXEN0) == 0 {
            return;
        }
        if self.rx_buffer.len() >= RX_FIFO_CAPACITY {
            // Receive buffer full: new frame is lost, data overrun.
            self.ucsr0a |= 1 << DOR0;
            return;
        }
        self.rx_buffer.push_back(frame);
        self.ucsr0a |= 1 << RXC0;
        // The status bits visible at UDR0 belong to the frame at the front.
        self.refresh_rx_status();
    }

    /// Number of system clock cycles for one complete UART frame at the current
    /// baud configuration.
    ///
    /// Bit time = 16 * (UBRR0 + 1) cycles (8 * (UBRR0 + 1) in U2X0 double-speed
    /// mode). Frame length = 1 start + data bits + optional parity + stop bits.
    pub fn frame_cycles(&self) -> u64 {
        let div: u64 = if self.ucsr0a & (1 << U2X0) != 0 {
            8
        } else {
            16
        };
        let cycles_per_bit = div * (self.ubrr0 as u64 + 1);
        cycles_per_bit * self.frame_bits()
    }

    /// Number of bits in one frame: start + data + parity + stop.
    fn frame_bits(&self) -> u64 {
        // UCSZ0[1:0] in UCSR0C bits 2:1; UCSZ02 in UCSR0B bit 2.
        let ucsz_low = (self.ucsr0c >> 1) & 0x03;
        let ucsz_high = (self.ucsr0b >> 2) & 0x01;
        let data_bits = match (ucsz_high << 2) | ucsz_low {
            0 => 5,
            1 => 6,
            2 => 7,
            3 => 8,
            7 => 9,
            // Reserved encodings: treat as 8 (the reset/default character size).
            _ => 8,
        };
        // Parity: UPM0[1:0] in UCSR0C bits 5:4; 2/3 = enabled (even/odd).
        let parity = if (self.ucsr0c >> 4) & 0x02 != 0 { 1 } else { 0 };
        // Stop bits: USBS0 in UCSR0C bit 3; 1 = two stop bits.
        let stop = if self.ucsr0c & (1 << 3) != 0 { 2 } else { 1 };
        1 + data_bits + parity + stop
    }

    /// Advance the receiver by one system clock cycle, delivering any in-flight
    /// frame whose wire time has elapsed. Returns true if a frame was committed.
    pub fn tick(&mut self) -> bool {
        let mut committed = false;
        // At most one frame finishes per tick under normal baud rates, but loop
        // defensively in case multiple zero-length frames are queued.
        while let Some(front) = self.rx_pending.front_mut() {
            if front.cycles_left > 1 {
                front.cycles_left -= 1;
                break;
            }
            let frame = self.rx_pending.pop_front().unwrap().frame;
            self.commit_rx(frame);
            committed = true;
        }
        committed
    }

    /// Consume the front of the RX buffer (called when firmware reads UDR0).
    /// Updates rx_data and clears RXC0 if buffer becomes empty.
    pub fn consume_rx(&mut self) {
        if let Some(frame) = self.rx_buffer.pop_front() {
            self.rx_data = frame;
        }
        if self.rx_buffer.is_empty() {
            self.ucsr0a &= !(1 << RXC0);
            // Reading the last byte also clears DOR0 (overrun condition resolved).
            self.ucsr0a &= !(1 << DOR0);
        }
        self.refresh_rx_status();
    }

    /// Reflect the front frame's FE0/UPE0 status into UCSR0A. These bits are
    /// valid until the receive buffer (UDR0) is read, per the datasheet, and
    /// always track the frame currently at the front of the FIFO. When the FIFO
    /// is empty there is no current frame, so both bits are cleared.
    fn refresh_rx_status(&mut self) {
        self.ucsr0a &= !((1 << FE0) | (1 << UPE0));
        if let Some(frame) = self.rx_buffer.front() {
            if frame.frame_error {
                self.ucsr0a |= 1 << FE0;
            }
            if frame.parity_error {
                self.ucsr0a |= 1 << UPE0;
            }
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
            0xC6 => Some(
                self.rx_buffer
                    .front()
                    .map(|f| f.byte)
                    .unwrap_or(self.rx_data.byte),
            ),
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
                // Preserve writable control bits (U2X0, MPCM0). FE0/DOR0/UPE0
                // and RXC0/UDRE0 are read-only and unaffected by writes here.
                const WRITABLE_MASK: u8 = (1 << U2X0) | (1 << MPCM0);
                self.ucsr0a = (self.ucsr0a & !WRITABLE_MASK) | (value & WRITABLE_MASK);
                true
            }
            0xC1 => {
                let old = self.ucsr0b;
                self.ucsr0b = value;
                // If RXEN0 was just cleared, flush RX buffer/in-flight frames
                // and clear the RX status flags (RXC0/DOR0/FE0/UPE0).
                if old & (1 << RXEN0) != 0 && value & (1 << RXEN0) == 0 {
                    self.rx_buffer.clear();
                    self.rx_pending.clear();
                    self.ucsr0a &= !((1 << RXC0) | (1 << DOR0) | (1 << FE0) | (1 << UPE0));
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
                let txen = self.ucsr0b & (1 << TXEN0) != 0;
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
        assert_eq!(usart.rx_data.byte, b'X');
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
        assert_eq!(usart.rx_data.byte, b'A');
        assert!(
            usart.ucsr0a & (1 << RXC0) != 0,
            "RXC0 should stay set with data remaining"
        );
        usart.consume_rx();
        assert_eq!(usart.rx_data.byte, b'B');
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

    fn rx_enabled() -> AvrUsart {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << RXEN0);
        usart
    }

    #[test]
    fn fifo_preserves_order() {
        let mut usart = rx_enabled();
        // Inject more bytes than the buffer holds, reading as we go so nothing
        // overruns; verify they come out in injection order.
        let mut out = Vec::new();
        for &b in b"abc" {
            usart.inject_rx(b);
            out.push(usart.io_read(0xC6).unwrap());
            usart.consume_rx();
        }
        assert_eq!(out, b"abc");
    }

    // === Overrun (DOR0) ===

    #[test]
    fn overrun_sets_dor0_and_drops_byte() {
        let mut usart = rx_enabled();
        // Fill the FIFO to capacity, then one more.
        for &b in b"1234" {
            usart.inject_rx(b);
        }
        assert!(usart.ucsr0a & (1 << DOR0) != 0, "DOR0 should be set");
        // Only RX_FIFO_CAPACITY bytes are retained, in order; the rest are dropped.
        let mut out = Vec::new();
        while usart.ucsr0a & (1 << RXC0) != 0 {
            out.push(usart.io_read(0xC6).unwrap());
            usart.consume_rx();
        }
        let expected: Vec<u8> = b"1234".iter().take(RX_FIFO_CAPACITY).copied().collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn two_unread_bytes_then_third_overruns() {
        // ATmega328P has a two-level receive FIFO (datasheet §24.8): with two
        // bytes unread in UDR0, a third completed frame finds the buffer full,
        // so it is lost and DOR0 is set. Only the first two bytes are readable.
        let mut usart = rx_enabled();
        usart.inject_rx(b'1');
        usart.inject_rx(b'2');
        assert_eq!(
            usart.ucsr0a & (1 << DOR0),
            0,
            "no overrun with two buffered"
        );
        usart.inject_rx(b'3'); // third frame: buffer full, lost
        assert!(
            usart.ucsr0a & (1 << DOR0) != 0,
            "DOR0 should set when a third frame completes with two unread"
        );
        let mut out = Vec::new();
        while usart.ucsr0a & (1 << RXC0) != 0 {
            out.push(usart.io_read(0xC6).unwrap());
            usart.consume_rx();
        }
        assert_eq!(out, b"12", "only two bytes readable; third is lost");
    }

    #[test]
    fn dor0_clears_when_buffer_drained() {
        let mut usart = rx_enabled();
        for &b in b"1234" {
            usart.inject_rx(b);
        }
        assert!(usart.ucsr0a & (1 << DOR0) != 0);
        // Drain everything.
        while usart.ucsr0a & (1 << RXC0) != 0 {
            usart.consume_rx();
        }
        assert_eq!(
            usart.ucsr0a & (1 << DOR0),
            0,
            "DOR0 should clear when empty"
        );
    }

    #[test]
    fn no_overrun_after_reading() {
        let mut usart = rx_enabled();
        // Fill the buffer exactly to capacity.
        for b in 0..RX_FIFO_CAPACITY as u8 {
            usart.inject_rx(b'0' + b);
        }
        // Make room by reading one, then inject one more: no overrun.
        usart.consume_rx();
        usart.inject_rx(b'9');
        assert_eq!(usart.ucsr0a & (1 << DOR0), 0, "DOR0 should not be set");
    }

    // === Frame error flags (FE0/UPE0) ===

    #[test]
    fn frame_error_visible_in_ucsr0a() {
        let mut usart = rx_enabled();
        usart.inject_rx_frame(RxFrame {
            byte: b'E',
            frame_error: true,
            parity_error: false,
        });
        assert!(usart.ucsr0a & (1 << FE0) != 0, "FE0 should be set");
        assert_eq!(usart.ucsr0a & (1 << UPE0), 0, "UPE0 should be clear");
        // Reading the byte advances to an empty buffer; status clears.
        usart.consume_rx();
        assert_eq!(usart.ucsr0a & (1 << FE0), 0, "FE0 should clear once read");
    }

    #[test]
    fn parity_error_visible_in_ucsr0a() {
        let mut usart = rx_enabled();
        usart.inject_rx_frame(RxFrame {
            byte: b'P',
            frame_error: false,
            parity_error: true,
        });
        assert!(usart.ucsr0a & (1 << UPE0) != 0, "UPE0 should be set");
    }

    #[test]
    fn error_flags_track_front_frame() {
        let mut usart = rx_enabled();
        usart.inject_rx(b'A'); // clean
        usart.inject_rx_frame(RxFrame {
            byte: b'B',
            frame_error: true,
            parity_error: false,
        });
        // Front is the clean 'A' frame: no FE0 yet.
        assert_eq!(usart.ucsr0a & (1 << FE0), 0);
        usart.consume_rx(); // advance to 'B'
        assert!(
            usart.ucsr0a & (1 << FE0) != 0,
            "FE0 should reflect 'B' frame"
        );
    }

    // === Baud-rate-dependent receive timing ===

    #[test]
    fn frame_cycles_default_8n1() {
        // Reset config: 8N1 (10 bits), normal speed. UBRR0 = 103 → 9600 @ 16MHz.
        let mut usart = AvrUsart::new();
        usart.io_write(0xC4, 103);
        usart.io_write(0xC5, 0);
        // 16 * (103 + 1) cycles/bit * 10 bits = 16640.
        assert_eq!(usart.frame_cycles(), 16 * 104 * 10);
    }

    #[test]
    fn frame_cycles_u2x_halves_bit_time() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC0, 1 << U2X0);
        usart.io_write(0xC4, 51);
        usart.io_write(0xC5, 0);
        assert_eq!(usart.frame_cycles(), 8 * 52 * 10);
    }

    #[test]
    fn frame_cycles_two_stop_bits() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC4, 0);
        usart.io_write(0xC5, 0);
        // 8N2: 1 start + 8 data + 0 parity + 2 stop = 11 bits.
        usart.io_write(0xC2, 0x06 | (1 << 3)); // 8-bit char + USBS0
        // UBRR0 = 0 → 16 cycles/bit, normal speed.
        assert_eq!(usart.frame_cycles(), 16 * 11);
    }

    #[test]
    fn timed_rx_delivers_after_frame_time() {
        let mut usart = rx_enabled();
        usart.io_write(0xC4, 0); // UBRR0 = 0 → 16 cycles/bit
        usart.io_write(0xC5, 0);
        let frame = usart.frame_cycles(); // 16 * 10 = 160
        usart.inject_rx_after_frame(b'Q');
        // Not yet received.
        for _ in 0..(frame - 1) {
            assert!(!usart.tick());
            assert_eq!(usart.ucsr0a & (1 << RXC0), 0, "RXC0 set too early");
        }
        // Final tick commits the byte.
        assert!(usart.tick(), "frame should commit on the final cycle");
        assert!(usart.ucsr0a & (1 << RXC0) != 0);
        assert_eq!(usart.io_read(0xC6), Some(b'Q'));
    }

    #[test]
    fn timed_rx_ignored_when_rxen_clear() {
        let mut usart = AvrUsart::new(); // RXEN0 not set
        usart.inject_rx_after_frame(b'Q');
        for _ in 0..10_000 {
            usart.tick();
        }
        assert_eq!(usart.ucsr0a & (1 << RXC0), 0);
    }

    #[test]
    fn timed_rx_preserves_order() {
        let mut usart = rx_enabled();
        usart.io_write(0xC4, 0);
        usart.io_write(0xC5, 0);
        let frame = usart.frame_cycles();
        usart.inject_rx_after_frame(b'X');
        usart.inject_rx_after_frame(b'Y');
        // Run long enough for both frames (queued back-to-back).
        for _ in 0..(frame * 2 + 4) {
            usart.tick();
        }
        let mut out = Vec::new();
        while usart.ucsr0a & (1 << RXC0) != 0 {
            out.push(usart.io_read(0xC6).unwrap());
            usart.consume_rx();
        }
        assert_eq!(out, b"XY");
    }

    #[test]
    fn disable_rxen_flushes_in_flight() {
        let mut usart = rx_enabled();
        usart.io_write(0xC4, 0);
        usart.io_write(0xC5, 0);
        usart.inject_rx_after_frame(b'Z');
        usart.io_write(0xC1, 0); // disable RXEN0
        for _ in 0..10_000 {
            usart.tick();
        }
        assert_eq!(
            usart.ucsr0a & (1 << RXC0),
            0,
            "in-flight frame should be dropped"
        );
    }

    // === Property-based tests ===
    use proptest::prelude::*;

    proptest! {
        /// Bytes injected immediately come out of UDR0 in FIFO order, up to the
        /// hardware buffer capacity; any excess is dropped and sets DOR0.
        #[test]
        fn prop_fifo_order_and_overrun(bytes in proptest::collection::vec(any::<u8>(), 0..8)) {
            let mut usart = rx_enabled();
            for &b in &bytes {
                usart.inject_rx(b);
            }
            let expected: Vec<u8> = bytes.iter().take(RX_FIFO_CAPACITY).copied().collect();
            let mut out = Vec::new();
            while usart.ucsr0a & (1 << RXC0) != 0 {
                out.push(usart.io_read(0xC6).unwrap());
                usart.consume_rx();
            }
            prop_assert_eq!(out, expected);
            if bytes.len() > RX_FIFO_CAPACITY {
                // Overrun occurred, but DOR0 is cleared once the buffer drains.
                prop_assert_eq!(usart.ucsr0a & (1 << DOR0), 0);
            }
        }

        /// A timed frame is delivered exactly on the frame-time boundary,
        /// regardless of UBRR0, and never before.
        #[test]
        fn prop_timed_rx_arrives_on_boundary(ubrr in 0u16..=20) {
            let mut usart = rx_enabled();
            usart.io_write(0xC4, (ubrr & 0xFF) as u8);
            usart.io_write(0xC5, (ubrr >> 8) as u8);
            let frame = usart.frame_cycles();
            usart.inject_rx_after_frame(b'M');
            for _ in 0..(frame - 1) {
                prop_assert!(!usart.tick());
            }
            prop_assert!(usart.tick());
            prop_assert!(usart.ucsr0a & (1 << RXC0) != 0);
            prop_assert_eq!(usart.io_read(0xC6), Some(b'M'));
        }
    }
}
