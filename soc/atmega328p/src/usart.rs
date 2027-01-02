//! ATmega328P USART0 (TX + RX).
//!
//! I/O register addresses (data memory):
//! - UCSR0A: 0xC0 (status)
//! - UCSR0B: 0xC1 (control B)
//! - UCSR0C: 0xC2 (control C)
//! - UBRR0L: 0xC4 (baud rate low)
//! - UBRR0H: 0xC5 (baud rate high)
//! - UDR0:   0xC6 (data register — separate TX/RX at the same address)

mod line;

use crate::{
    gpio::{AvrGpio, Pins},
    spi::{self, Frame},
};
use line::{Format, Received, Receiver, Sampling};
use mimop::components::spi_target::{SpiLinks, SpiPort};
use std::collections::VecDeque;

// Pins on port D.
const RXD: u8 = 1 << 0;
const TXD: u8 = 1 << 1;
const XCK: u8 = 1 << 4;

/// What clocks the shift registers (section 20.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Asynchronous,
    /// Synchronous with XCK as an output. The clock runs while the transmitter or the
    /// receiver is on.
    Master,
    /// Synchronous with XCK as an input.
    Slave,
    /// Master SPI mode, section 21.
    Spi,
}

/// Clocks between an edge on XCK and its effect (section 20.3.3).
const XCK_DELAY: u8 = 2;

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
const TXB80: u8 = 0; // Transmit Data Bit 8 (9-bit mode)
const RXB80: u8 = 1; // Receive Data Bit 8 (9-bit mode)
const UCSZ02: u8 = 2; // Character Size bit 2
const TXEN0: u8 = 3; // Transmitter Enable
const RXEN0: u8 = 4; // Receiver Enable
const UDRIE0: u8 = 5; // Data Register Empty Interrupt Enable
const TXCIE0: u8 = 6; // TX Complete Interrupt Enable
const RXCIE0: u8 = 7; // RX Complete Interrupt Enable
/// The three flags of UCSR0A sit at the same bits as their enables in UCSR0B.
const IRQ_MASK: u8 = 1 << RXCIE0 | 1 << TXCIE0 | 1 << UDRIE0;

/// USART0 RX interrupt vector (0-indexed).
pub const USART_RX_VECT: u32 = 18;
pub const USART_UDRE_VECT: u32 = 19;
pub const USART_TX_VECT: u32 = 20;

/// Frames that wait for a read of UDR0: two in the buffer and one in the shift
/// register. The start bit of a further frame sets DOR0 (section 20.11.2).
/// mimop then loses this new frame, as the datasheet does not say which one is lost.
const RX_CAPACITY: usize = 3;

/// Maximum number of frames that may be in flight on the virtual RX wire.
///
/// The wire model is unbounded in principle, but a host that pastes faster
/// than the emulated baud rate can drain would otherwise build an arbitrarily
/// long virtual-time arrival tail (which a *paused* emulator holds forever).
/// Kept in lockstep with the PL011 side (`pl011::RX_PENDING_CAP`).
const RX_PENDING_CAP: usize = 512;

/// Default clock for converting a host baud override to cycles before fuse setup.
const SYS_CLK_HZ: u64 = 16_000_000;

/// Outcome of a paced RX injection ([`AvrUsart::inject_rx_after_frame`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RxEnqueue {
    /// Frame queued on the wire.
    Accepted,
    /// RXEN0 is clear — the receiver is off and the frame is discarded.
    ReceiverDisabled,
    /// The wire queue is at `RX_PENDING_CAP`.
    QueueFull,
    /// Firmware has not programmed UBRR0 yet, so there is no line rate to
    /// pace against. Mirrors `pl011::RxEnqueue::BaudUnconfigured`.
    BaudUnconfigured,
}

/// One UART data frame, used to express RX error flags for an injected byte.
///
/// Mirrors the per-frame status bits the hardware latches into UCSR0A alongside
/// each received byte (FE0/UPE0). DOR0 is owned by the receiver, not the frame.
///
/// The optional 9th data bit (`bit9`) is exposed via UCSR0B.RXB8 when the USART
/// is configured for 9-bit characters (UCSZ = 0b111). For shorter character
/// sizes the bit is ignored on receive. It is also reused as the "address bit"
/// in MPCM0 multi-processor mode: when MPCM0=1 only frames with `bit9=true`
/// pass the address filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RxFrame {
    pub byte: u8,
    /// 9th data bit (only meaningful in 9-bit mode / MPCM0 address frames).
    pub bit9: bool,
    /// Frame error (missing stop bit).
    pub frame_error: bool,
    /// Parity error.
    pub parity_error: bool,
}

impl RxFrame {
    /// A normal, error-free 8-bit frame.
    pub fn ok(byte: u8) -> Self {
        Self {
            byte,
            bit9: false,
            frame_error: false,
            parity_error: false,
        }
    }

    /// A normal, error-free 9-bit frame.
    pub fn ok9(byte: u8, bit9: bool) -> Self {
        Self {
            byte,
            bit9,
            frame_error: false,
            parity_error: false,
        }
    }
}

/// USART0 peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrUsart {
    ucsr0a: u8,
    ucsr0b: u8,
    ucsr0c: u8,
    ubrr0: u16,
    tx_buffer: Vec<u8>,
    /// 9th data bit for each frame in `tx_buffer` (only meaningful in 9-bit
    /// mode). Indexed in lock-step with `tx_buffer`.
    tx_bit9_buffer: Vec<bool>,
    /// Receive FIFO. The front frame is the one currently visible at UDR0.
    rx_buffer: VecDeque<RxFrame>,
    /// The frame most recently popped from rx_buffer (for UDR0 reads via bus snapshot).
    rx_data: RxFrame,
    /// Bytes that have been injected on the wire but not yet fully clocked in.
    /// Each entry counts down `cycles_left` system clocks before it is committed
    /// to `rx_buffer`. This models baud-rate-dependent receive timing.
    rx_pending: VecDeque<PendingRx>,
    /// Whether firmware has written UBRR0H/UBRR0L at least once.
    ///
    /// UBRR0's reset value is 0, which is *also* a legal setting (1 Mbaud at
    /// 16 MHz), so the register alone cannot distinguish "untouched" from
    /// "deliberately set to the fastest rate". Tracking the write lets the
    /// paced RX path refuse to invent a line rate without penalising
    /// firmware that genuinely wants UBRR0 = 0.
    ubrr0_programmed: bool,
    /// Test/replay override: pace the RX wire at this baud instead of
    /// deriving it from UBRR0/U2X0. `None` (default) = use the registers.
    /// Mirrors `pl011::Uart::rx_baud_override`.
    rx_baud_override: Option<u32>,
    clock: u32,
    /// The transmit buffer behind UDR0.
    tx_waiting: Option<(u8, bool)>,
    tx_shift: Option<TxFrame>,
    receiver: Receiver,
    /// The byte on the wires in master SPI mode.
    spi: Option<Frame>,
    /// Components on XCK, TXD and RXD. Keys are linear pin numbers.
    pub(crate) port: SpiPort,
    /// Clocks since a synchronous master changed its data.
    phase: u32,
    /// DDR makes XCK an output.
    xck_output: bool,
    /// The levels at the last look. XCK is unknown after a change of the mode.
    xck: Option<bool>,
    rxd: bool,
    edge: Option<Edge>,
}

/// An edge on XCK that passes the synchronizer.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Edge {
    left: u8,
    level: bool,
    rxd: bool,
}

/// A frame in flight on the RX wire, delivered after `cycles_left` system clocks.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct PendingRx {
    frame: RxFrame,
    length: u64,
    cycles_left: u64,
    /// It started while no space was left for it.
    lost: bool,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct TxFrame {
    data: (u8, bool),
    /// The levels on TXD, the start bit first.
    levels: u16,
    bits: u8,
    /// Clocks per bit, or 1 when the edges of XCK count.
    bit: u32,
    cycles_left: u64,
}

impl TxFrame {
    fn level(&self) -> bool {
        let length = u64::from(self.bits) * u64::from(self.bit);
        // A synchronous frame waits for the next edge first.
        self.cycles_left > length
            || self.levels >> ((length - self.cycles_left) / u64::from(self.bit)) & 1 != 0
    }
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
            tx_bit9_buffer: Vec::new(),
            rx_buffer: VecDeque::new(),
            rx_data: RxFrame::default(),
            rx_pending: VecDeque::new(),
            ubrr0_programmed: false,
            rx_baud_override: None,
            clock: SYS_CLK_HZ as u32,
            tx_waiting: None,
            tx_shift: None,
            receiver: Receiver::default(),
            spi: None,
            port: SpiPort::default(),
            phase: 0,
            xck_output: false,
            xck: None,
            rxd: true,
            edge: None,
        }
    }
}

impl AvrUsart {
    pub(crate) fn receiver_enabled(&self) -> bool {
        self.ucsr0b & (1 << RXEN0) != 0
    }
    pub(crate) fn transmitter_enabled(&self) -> bool {
        self.ucsr0b & (1 << TXEN0) != 0
    }
    /// Whether XCK serves a synchronous mode.
    pub(crate) fn uses_clock(&self) -> bool {
        self.ucsr0c >> 6 & 1 != 0 && self.enabled()
    }
    pub(crate) fn is_spi_master(&self) -> bool {
        self.mode() == Mode::Spi && self.xck_output
    }
    pub fn parity_enabled(&self) -> bool {
        self.ucsr0c & (1 << 5) != 0
    }
    pub(crate) fn valid_saved_state(&self) -> bool {
        self.rx_buffer.len() <= RX_CAPACITY
            && self.rx_pending.len() <= RX_PENDING_CAP
            && self.tx_buffer.len() == self.tx_bit9_buffer.len()
            && self
                .rx_pending
                .iter()
                .all(|f| f.cycles_left > 0 && f.cycles_left <= f.length)
            && self
                .tx_shift
                .is_none_or(|f| f.cycles_left > 0 && f.bit > 0 && (1..=13).contains(&f.bits))
            && self.spi.as_ref().is_none_or(Frame::is_valid)
            && self.receiver.is_valid()
            && self.phase < self.period()
            && self
                .edge
                .is_none_or(|edge| (1..=XCK_DELAY).contains(&edge.left))
            && (self.tx_waiting.is_none() || self.tx_busy())
            && self.tx_waiting.is_none() == (self.ucsr0a & (1 << UDRE0) != 0)
            && self.rx_baud_override.is_none_or(|baud| baud > 0)
    }
    pub(crate) fn set_clock(&mut self, hz: u32) {
        if self.rx_baud_override.is_some() && hz != self.clock {
            for frame in &mut self.rx_pending {
                for clocks in [&mut frame.cycles_left, &mut frame.length] {
                    *clocks = crate::system::clock::rescale(*clocks, self.clock, hz).max(1);
                }
            }
        }
        self.clock = hz;
    }
    pub fn reset(&mut self) {
        *self = Self {
            tx_buffer: std::mem::take(&mut self.tx_buffer),
            tx_bit9_buffer: std::mem::take(&mut self.tx_bit9_buffer),
            rx_baud_override: self.rx_baud_override,
            port: std::mem::take(&mut self.port),
            clock: self.clock,
            ..Self::new()
        };
    }

    fn mode(&self) -> Mode {
        match self.ucsr0c >> 6 {
            1 if self.xck_output => Mode::Master,
            1 => Mode::Slave,
            3 => Mode::Spi,
            // mimop ignores UMSEL0[1:0] = 10, which is reserved.
            _ => Mode::Asynchronous,
        }
    }

    fn enabled(&self) -> bool {
        self.ucsr0b & (1 << RXEN0 | 1 << TXEN0) != 0
    }

    /// A disabled transmitter finishes its frames (section 20.7.5).
    fn tx_busy(&self) -> bool {
        self.tx_shift.is_some() || self.spi.is_some()
    }

    fn baud_clocks(&self) -> u32 {
        u32::from(self.ubrr0) + 1
    }

    /// Clocks of one period of XCK.
    fn period(&self) -> u32 {
        2 * self.baud_clocks()
    }

    fn sampling(&self) -> Sampling {
        Sampling {
            clocks: self.baud_clocks(),
            per_bit: if self.ucsr0a & (1 << U2X0) != 0 {
                8
            } else {
                16
            },
        }
    }

    /// Whether the XCK output runs.
    fn clocking(&self) -> bool {
        self.ucsr0c >> 6 == 1 && self.xck_output && (self.enabled() || self.tx_busy())
    }

    pub fn next_event_in(&self) -> u64 {
        self.next_rx_in().min(self.next_tx_in())
    }

    fn next_edge_in(&self) -> u64 {
        self.edge.map_or(u64::MAX, |edge| edge.left.into())
    }

    fn next_rx_in(&self) -> u64 {
        let mode = self.mode();
        if mode == Mode::Spi {
            return self.next_spi_in();
        }
        if mode == Mode::Slave {
            return self.next_edge_in();
        }
        if let Some(frame) = self.rx_pending.front() {
            return frame.cycles_left.max(1);
        }
        if mode == Mode::Asynchronous {
            self.receiver.next_sample_in().unwrap_or(u64::MAX)
        } else if self.samples_rxd() {
            self.next_sample_edge_in()
        } else {
            u64::MAX
        }
    }

    fn next_tx_in(&self) -> u64 {
        match self.mode() {
            Mode::Spi => self.next_spi_in(),
            Mode::Slave => self.next_edge_in(),
            _ => self.tx_shift.map_or(u64::MAX, |frame| frame.cycles_left),
        }
    }

    fn next_spi_in(&self) -> u64 {
        let frame = self.spi.as_ref().filter(|_| self.xck_output);
        frame.map_or(u64::MAX, Frame::left)
    }

    fn samples_rxd(&self) -> bool {
        self.receiver_enabled() && self.receiver.listens(self.rxd)
    }

    /// A synchronous master samples in the middle of a bit.
    fn next_sample_edge_in(&self) -> u64 {
        let (half, period) = (self.baud_clocks(), self.period());
        u64::from((half + period - 1 - self.phase) % period + 1)
    }

    /// When a pin changes.
    pub(crate) fn next_pin_event(&self) -> u64 {
        let mut next = self.next_edge_in();
        if self.clocking() {
            let half = self.baud_clocks();
            next = next.min(u64::from(half - self.phase % half));
        }
        if self.mode() == Mode::Slave {
            return next;
        }
        if let Some(frame) = &self.tx_shift {
            next = next.min((frame.cycles_left - 1) % u64::from(frame.bit) + 1);
        }
        if let Some(frame) = self.rx_pending.front() {
            let bits = u64::from(self.format().bits());
            let elapsed = frame.length - frame.cycles_left;
            let end = (elapsed * bits / frame.length + 1) * frame.length;
            next = next.min(end.div_ceil(bits) - elapsed);
        }
        if let Some(frame) = self.spi.as_ref().filter(|_| self.xck_output) {
            next = next.min(frame.next_edge_in());
        }
        next
    }

    /// True when clocking cannot change this peripheral.
    pub fn tick_idle(&self) -> bool {
        self.rx_pending.is_empty()
            && self.tx_shift.is_none()
            && self.receiver.next_sample_in().is_none()
            && self.spi.is_none()
            && self.edge.is_none()
            && !self.clocking()
    }

    /// Only an enabled interrupt makes the end of a frame visible to its dispatch.
    /// Window and slow-path accesses catch the USART up to the access cycle,
    /// so masked frame completions are visible before the FIFO is observed.
    pub fn next_irq_event_in(&self) -> u64 {
        let mut next = u64::MAX;
        if self.ucsr0b & (1 << RXCIE0) != 0 {
            next = self.next_rx_in();
        }
        if self.ucsr0b & (1 << TXCIE0 | 1 << UDRIE0) != 0 {
            next = next.min(self.next_tx_in());
        }
        next
    }

    /// Advance exactly `n` clocks, OR-ing completion events.
    #[inline]
    pub fn advance(&mut self, n: u64) -> bool {
        !self.tick_idle() && self.advance_active(n)
    }
    /// Advance if nothing happens but that a bit on TXD goes on, so that the pins stay as they
    /// are. Firmware that waits for UDRE0 looks at the USART many times within a bit.
    #[inline]
    pub(crate) fn advance_within_bit(&mut self, n: u64) -> bool {
        let alone = self.ucsr0c >> 6 == 0
            && self.rx_pending.is_empty()
            && self.receiver.next_sample_in().is_none()
            && self.spi.is_none()
            && self.edge.is_none();
        match &mut self.tx_shift {
            Some(frame) if alone && (frame.cycles_left - 1) % u64::from(frame.bit) >= n => {
                frame.cycles_left -= n;
                true
            }
            _ => false,
        }
    }

    // Keep the receive path out of the idle peripheral tick loop.
    #[inline(never)]
    fn advance_active(&mut self, mut n: u64) -> bool {
        let mut event = false;
        while n > 0 && !self.tick_idle() {
            let step = n.min(self.next_event_in());
            event |= self.step(step);
            n -= step;
        }
        event
    }

    /// Advance at most to the next event. Returns whether a frame has ended.
    fn step(&mut self, clocks: u64) -> bool {
        match self.mode() {
            Mode::Asynchronous => {
                let received = if self.rx_pending.is_empty() {
                    self.sample_rxd(clocks)
                } else {
                    self.advance_rx(clocks)
                };
                self.advance_tx(clocks) | received
            }
            Mode::Master => {
                let received = if !self.rx_pending.is_empty() {
                    self.advance_rx(clocks)
                } else if self.samples_rxd() && self.next_sample_edge_in() == clocks {
                    self.clock_rxd(self.rxd)
                } else {
                    false
                };
                if self.clocking() {
                    let phase = u64::from(self.phase) + clocks;
                    self.phase = (phase % u64::from(self.period())) as u32;
                }
                self.advance_tx(clocks) | received
            }
            Mode::Slave => {
                let Some(edge) = &mut self.edge else {
                    return false;
                };
                edge.left -= clocks as u8;
                if edge.left != 0 {
                    return false;
                }
                self.pass_edge()
            }
            Mode::Spi => self.advance_spi(clocks),
        }
    }

    fn pass_edge(&mut self) -> bool {
        let Some(edge) = self.edge.take() else {
            return false;
        };
        if edge.level != self.polarity() {
            let clocks = self.tx_shift.map_or(0, |f| f.cycles_left.min(f.bit.into()));
            self.advance_tx(clocks)
        } else if let Some(frame) = self.rx_pending.front() {
            let bit = frame.length.div_ceil(self.frame_bits());
            self.advance_rx(frame.cycles_left.min(bit))
        } else {
            self.clock_rxd(edge.rxd)
        }
    }

    /// UCPOL0. Without it, data changes at the rising edge of XCK.
    fn polarity(&self) -> bool {
        self.ucsr0c & 1 != 0
    }

    fn sample_rxd(&mut self, clocks: u64) -> bool {
        let (sampling, format) = (self.sampling(), self.format());
        let full = self.rx_buffer.len() >= RX_CAPACITY;
        let received = self
            .receiver
            .advance(clocks, self.rxd, sampling, format, full);
        self.take(received)
    }

    fn clock_rxd(&mut self, level: bool) -> bool {
        if !self.receiver_enabled() {
            return false;
        }
        let full = self.rx_buffer.len() >= RX_CAPACITY;
        let received = self.receiver.clock(level, self.format(), full);
        self.take(received)
    }

    fn take(&mut self, received: Received) -> bool {
        match received {
            Received::Nothing => false,
            Received::Started => {
                self.ucsr0a |= 1 << DOR0;
                false
            }
            Received::Frame(frame) => self.commit_rx(frame),
        }
    }

    fn advance_spi(&mut self, clocks: u64) -> bool {
        let Some(frame) = self.spi.as_mut().filter(|_| self.xck_output) else {
            return false;
        };
        let Some(byte) = frame.advance(clocks, self.rxd) else {
            return false;
        };
        self.spi = None;
        let byte = self.ordered(byte);
        self.commit_rx(RxFrame::ok(byte));
        if let Some((byte, _)) = self.tx_waiting.take() {
            self.ucsr0a |= 1 << UDRE0;
            self.start_spi(byte);
        } else {
            self.ucsr0a |= 1 << TXC0;
        }
        true
    }

    fn start_spi(&mut self, byte: u8) {
        let byte = self.ordered(byte);
        let cpha = self.ucsr0c & 2 != 0;
        let half = self.baud_clocks();
        self.spi = Some(Frame::exchange(&mut self.port, byte, half, cpha));
    }

    /// UDORD0 selects the order of the bits in master SPI mode.
    fn ordered(&self, byte: u8) -> u8 {
        if self.ucsr0c & 4 != 0 {
            byte.reverse_bits()
        } else {
            byte
        }
    }

    /// Whether the USART has to see each change of the pins.
    #[inline(always)]
    pub(crate) fn uses_pins(&self) -> bool {
        self.enabled() || self.port.has_routes()
    }

    /// Look at RXD and XCK, and show the components their pins. An RXD that nothing
    /// drives is idle.
    pub(crate) fn observe_pins(&mut self, gpio: &AvrGpio) {
        let portd = &gpio.portd;
        let output = portd.ddr() & XCK != 0;
        if output != self.xck_output {
            self.xck_output = output;
            self.restart_line();
        }
        self.rxd = portd.held_low(RXD) == 0;
        let mode = self.mode();
        if !self.rx_pending.is_empty() {
            // The frames of a host do not pass the sampling of the pin.
            self.receiver.pass(self.rxd);
        } else if mode == Mode::Asynchronous && self.receiver_enabled() {
            self.receiver.observe(self.rxd, self.sampling());
        } else if self.rxd {
            self.receiver.pass(true);
        }
        if mode == Mode::Slave {
            let level = portd.level() & XCK != 0;
            if self.xck.replace(level).is_some_and(|old| old != level) {
                self.pass_edge();
                self.edge = Some(Edge {
                    left: XCK_DELAY,
                    level,
                    rxd: self.rxd,
                });
            }
        }
        if self.port.has_routes() {
            let master = mode == Mode::Spi;
            let links = SpiLinks {
                sck: master && output,
                mosi: master && self.transmitter_enabled(),
                miso: master && self.receiver_enabled(),
            };
            spi::show_pins(&mut self.port, gpio, links);
        }
    }

    /// Another clock source or mode starts without the history of the old one.
    fn restart_line(&mut self) {
        self.receiver = Receiver::default();
        self.xck = None;
        self.edge = None;
        self.phase = self.baud_clocks();
    }

    pub(crate) fn pins(&self) -> Pins {
        let mut pins = Pins::default();
        let transmitting = self.transmitter_enabled() || self.tx_busy();
        if transmitting {
            pins.direction = (TXD, TXD);
            let level = match (&self.tx_shift, &self.spi) {
                (Some(frame), _) => frame.level(),
                (_, Some(frame)) => frame.output(),
                _ => true,
            };
            pins.output = (TXD, if level { TXD } else { 0 });
        }
        if self.receiver_enabled() {
            pins.direction.0 |= RXD;
        }
        if self.ucsr0c >> 6 & 1 != 0 {
            let level = match &self.spi {
                _ if self.ucsr0c >> 7 == 0 => self.phase < self.baud_clocks(),
                Some(frame) => frame.clock(),
                None => false,
            };
            pins.output.0 |= XCK;
            pins.output.1 |= if level != self.polarity() { XCK } else { 0 };
        }
        let wire = match self.rx_pending.front() {
            Some(pending) => {
                let format = self.format();
                let elapsed = pending.length - pending.cycles_left;
                let bit = elapsed * u64::from(format.bits()) / pending.length;
                Some(format.encode(&pending.frame) >> bit & 1 != 0)
            }
            None => self.spi.as_ref().and_then(Frame::reply),
        };
        if let Some(level) = wire {
            pins.wires = (RXD, if level { RXD } else { 0 });
        }
        pins
    }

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

    /// Inject a 9-bit RX frame immediately. The 9th bit ends up in UCSR0B.RXB8
    /// once the frame is at the front of the receive FIFO. In 9-bit MPCM0 mode
    /// the 9th bit also serves as the address-vs-data discriminator.
    pub fn inject_rx_9bit(&mut self, byte: u8, bit9: bool) {
        self.commit_rx(RxFrame::ok9(byte, bit9));
    }

    /// Whether the USART is currently configured for 9-bit data
    /// (UCSZ = 0b111: UCSZ02 in UCSR0B.bit2 and `UCSZ0[1:0]` in `UCSR0C.bit[2:1]`).
    pub fn is_9bit_mode(&self) -> bool {
        let ucsz_low = (self.ucsr0c >> 1) & 0x03;
        let ucsz_high = (self.ucsr0b >> UCSZ02) & 0x01;
        ((ucsz_high << 2) | ucsz_low) == 7
    }

    /// True if MPCM0 (UCSR0A.MPCM0) is asserted.
    pub fn mpcm0(&self) -> bool {
        self.ucsr0a & (1 << MPCM0) != 0
    }

    /// Inject a received byte that arrives after one full frame time at the
    /// currently configured baud rate (UBRR0/U2X0/frame format).
    ///
    /// The byte is held in flight and committed to the RX FIFO by [`tick`] once
    /// `frame_cycles()` system clocks have elapsed. This models baud-rate
    /// dependent receive timing in virtual time. Ignored if RXEN0 is not set.
    ///
    /// [`tick`]: AvrUsart::tick
    pub fn inject_rx_after_frame(&mut self, byte: u8) -> RxEnqueue {
        self.inject_rx_frame_after(RxFrame::ok(byte))
    }

    /// Like [`inject_rx_after_frame`] but with explicit frame error flags.
    ///
    /// [`inject_rx_after_frame`]: AvrUsart::inject_rx_after_frame
    pub fn inject_rx_frame_after(&mut self, frame: RxFrame) -> RxEnqueue {
        if !self.receiver_enabled() || self.mode() == Mode::Spi {
            return RxEnqueue::ReceiverDisabled;
        }
        if self.rx_pending.len() >= RX_PENDING_CAP {
            return RxEnqueue::QueueFull;
        }
        if !self.is_rx_baud_configured() {
            return RxEnqueue::BaudUnconfigured;
        }
        let length = self.rx_frame_cycles();
        self.rx_pending.push_back(PendingRx {
            frame,
            length,
            cycles_left: length,
            lost: false,
        });
        if self.rx_pending.len() == 1 {
            self.begin_rx();
        }
        RxEnqueue::Accepted
    }

    /// Whether the paced RX path has a line rate to work from.
    ///
    /// False only in the reset state: RXEN0 may legally be set before
    /// UBRR0 is written, and pacing that window off the reset value would
    /// clock bytes in at F_CPU/16 (1 Mbaud — 104× a 9600-baud firmware's
    /// intent). The 2-deep receive buffer then turns the burst into a
    /// silent DOR0 drop, so the paced path refuses instead and lets the
    /// host say why. The immediate [`inject_rx`](AvrUsart::inject_rx) path
    /// and [`set_rx_baud_override`](AvrUsart::set_rx_baud_override) both
    /// bypass this.
    fn is_rx_baud_configured(&self) -> bool {
        self.rx_baud_override.is_some() || self.ubrr0_programmed || self.mode() == Mode::Slave
    }

    /// Pin the paced RX path to a fixed baud, ignoring UBRR0/U2X0.
    ///
    /// Intended for fixtures and deterministic replay, where the arrival
    /// cadence belongs to the scenario rather than to the firmware. `None`
    /// (the default) restores register-derived pacing; `Some(0)` is treated
    /// as "no override" rather than dividing by zero. Counterpart of
    /// `pl011::Uart::set_rx_baud_override`.
    pub fn set_rx_baud_override(&mut self, baud: Option<u32>) {
        self.rx_baud_override = baud.filter(|b| *b > 0);
    }

    /// The currently active paced-RX baud override, if any.
    pub fn rx_baud_override(&self) -> Option<u32> {
        self.rx_baud_override
    }

    /// Frame time used by the paced RX wire, in system clock cycles.
    ///
    /// Equal to [`frame_cycles`](AvrUsart::frame_cycles) unless a baud
    /// override is in force, in which case the bit time comes from the
    /// override instead of UBRR0. Floored at one cycle so a degenerate
    /// override still advances virtual time.
    pub fn rx_frame_cycles(&self) -> u64 {
        match self.rx_baud_override.filter(|_| self.mode() != Mode::Slave) {
            Some(baud) => (u64::from(self.clock) * self.frame_bits() / u64::from(baud)).max(1),
            None => self.frame_cycles(),
        }
    }

    /// Number of frames currently in flight on the RX wire.
    pub fn pending_rx_len(&self) -> usize {
        self.rx_pending.len()
    }

    /// Receive a frame that has passed the receive shift register.
    fn commit_rx(&mut self, mut frame: RxFrame) -> bool {
        if !self.receiver_enabled() {
            return false;
        }
        let spi = self.mode() == Mode::Spi;
        // The ninth bit or, with up to eight data bits, the first stop bit
        // marks an address (section 20.9).
        let address = if self.is_9bit_mode() {
            frame.bit9
        } else {
            !frame.frame_error
        };
        if self.mpcm0() && !address && !spi {
            return false;
        }
        if self.rx_buffer.len() >= RX_CAPACITY {
            self.ucsr0a |= 1 << DOR0;
            return false;
        }
        frame.byte &= self.data_mask();
        self.rx_buffer.push_back(frame);
        self.ucsr0a |= 1 << RXC0;
        // The status bits visible at UDR0 belong to the frame at the front.
        self.refresh_rx_status();
        true
    }

    /// The start bit of the first frame on the wire has arrived.
    fn begin_rx(&mut self) {
        let full = self.rx_buffer.len() >= RX_CAPACITY;
        if let Some(pending) = self.rx_pending.front_mut()
            && full
        {
            pending.lost = true;
            self.ucsr0a |= 1 << DOR0;
        }
    }

    /// Characters of five to seven bits leave the upper bits of UDR0 at 0.
    fn data_mask(&self) -> u8 {
        match (self.ucsr0c >> 1) & 3 {
            _ if self.ucsr0c >> 6 == 3 => 0xff,
            _ if self.ucsr0b & (1 << UCSZ02) != 0 => 0xff,
            bits => 0xff >> (3 - bits),
        }
    }

    /// Number of system clock cycles for one complete UART frame at the current
    /// baud configuration.
    ///
    /// Bit time = 16 * (UBRR0 + 1) cycles (8 * (UBRR0 + 1) in U2X0 double-speed
    /// mode). Frame length = 1 start + data bits + optional parity + stop bits.
    pub fn frame_cycles(&self) -> u64 {
        u64::from(self.bit_clocks()) * self.frame_bits()
    }

    /// Clocks per bit. With XCK as an input the line counts its edges instead.
    fn bit_clocks(&self) -> u32 {
        match self.mode() {
            Mode::Asynchronous => self.sampling().per_bit * self.baud_clocks(),
            Mode::Master | Mode::Spi => self.period(),
            Mode::Slave => 1,
        }
    }

    /// TX framing and exact bit time in system clock cycles.
    pub fn tx_line_config(&self) -> Option<mimop::board_io::UartLineConfig> {
        self.line_config(false)
    }

    /// RX framing, including the replay baud override.
    pub fn rx_line_config(&self) -> Option<mimop::board_io::UartLineConfig> {
        self.line_config(true)
    }

    fn line_config(&self, rx: bool) -> Option<mimop::board_io::UartLineConfig> {
        use mimop::board_io::{UartLineConfig, UartParity};
        if !(self.ubrr0_programmed || rx && self.rx_baud_override.is_some()) {
            return None;
        }
        if matches!(self.mode(), Mode::Slave | Mode::Spi) {
            return None;
        }
        let (bit_ticks_num, bit_ticks_den) = match self.rx_baud_override {
            Some(baud) if rx => (self.clock.into(), baud.into()),
            _ => (self.bit_clocks().into(), 1),
        };
        let width = ((self.ucsr0b >> UCSZ02) & 1) << 2 | ((self.ucsr0c >> 1) & 3);
        let data_bits = match width {
            0..=3 => 5 + width,
            7 => 9,
            _ => return None,
        };
        let parity = match (self.ucsr0c >> 4) & 3 {
            0 => UartParity::None,
            2 => UartParity::Even,
            3 => UartParity::Odd,
            _ => return None,
        };
        Some(UartLineConfig {
            bit_ticks_num,
            bit_ticks_den,
            data_bits,
            parity,
            stop_bits: if self.ucsr0c & 8 != 0 { 2 } else { 1 },
        })
    }

    fn format(&self) -> Format {
        let width = ((self.ucsr0b >> UCSZ02) & 1) << 2 | ((self.ucsr0c >> 1) & 3);
        Format {
            data_bits: match width {
                0..=3 => 5 + width,
                7 => 9,
                // Reserved encodings: treat as 8 (the reset/default character size).
                _ => 8,
            },
            parity: (self.ucsr0c >> 5 & 1 != 0).then_some(self.ucsr0c >> 4 & 1 != 0),
            stop_bits: 1 + (self.ucsr0c >> 3 & 1),
        }
    }

    /// Number of bits in one frame: start + data + parity + stop.
    fn frame_bits(&self) -> u64 {
        if self.mode() == Mode::Spi {
            8
        } else {
            self.format().bits().into()
        }
    }

    /// Advance one system clock cycle. Returns whether a frame has ended, unless the
    /// address filter or an overrun dropped it.
    pub fn tick(&mut self) -> bool {
        self.advance(1)
    }

    /// Move the frames of a host by clocks, or by bits when XCK is an input.
    fn advance_rx(&mut self, clocks: u64) -> bool {
        let Some(front) = self.rx_pending.front_mut() else {
            return false;
        };
        front.cycles_left -= clocks;
        if front.cycles_left != 0 {
            return false;
        }
        let PendingRx { frame, lost, .. } = self.rx_pending.pop_front().unwrap();
        let committed = !lost && self.commit_rx(frame);
        self.begin_rx();
        committed
    }

    fn advance_tx(&mut self, clocks: u64) -> bool {
        let Some(frame) = &mut self.tx_shift else {
            return false;
        };
        frame.cycles_left -= clocks;
        if frame.cycles_left != 0 {
            return false;
        }
        let (byte, bit9) = frame.data;
        self.tx_buffer.push(byte);
        self.tx_bit9_buffer.push(bit9);
        self.tx_shift = None;
        if let Some(data) = self.tx_waiting.take() {
            self.ucsr0a |= 1 << UDRE0;
            self.start_tx(data, 0);
        } else {
            self.ucsr0a |= 1 << TXC0;
        }
        true
    }

    /// Start a frame after `wait` clocks, or bits when XCK is an input.
    fn start_tx(&mut self, data: (u8, bool), wait: u32) {
        let format = self.format();
        let (byte, bit9) = data;
        self.tx_shift = Some(TxFrame {
            data,
            levels: format.encode(&RxFrame::ok9(byte, bit9)),
            bits: format.bits(),
            bit: self.bit_clocks(),
            cycles_left: self.frame_cycles() + u64::from(wait),
        });
    }

    /// Put a write to UDR0 into the free shift register.
    fn transmit(&mut self, data: (u8, bool)) {
        match self.mode() {
            Mode::Spi => self.start_spi(data.0),
            Mode::Asynchronous => self.start_tx(data, 0),
            Mode::Slave => self.start_tx(data, 1),
            Mode::Master => {
                let period = self.period();
                self.start_tx(data, (period - self.phase) % period);
            }
        }
    }

    #[inline(always)]
    pub fn irq_pending(&self) -> bool {
        self.ucsr0a & self.ucsr0b & IRQ_MASK != 0
    }
    /// The enabled interrupt with the lowest vector.
    pub fn pending_vector(&self) -> Option<u32> {
        let pending = self.ucsr0a & self.ucsr0b;
        if pending & (1 << RXC0) != 0 {
            Some(USART_RX_VECT)
        } else if pending & (1 << UDRE0) != 0 {
            Some(USART_UDRE_VECT)
        } else if pending & (1 << TXC0) != 0 {
            Some(USART_TX_VECT)
        } else {
            None
        }
    }
    /// Executing the transmit complete interrupt clears its flag (section 20.7.3).
    pub fn enter_irq(&mut self, vector: u32) {
        if vector == USART_TX_VECT {
            self.ucsr0a &= !(1 << TXC0);
        }
    }

    /// Consume the front of the RX buffer (called when firmware reads UDR0).
    /// Updates rx_data and clears RXC0 if buffer becomes empty.
    pub fn consume_rx(&mut self) {
        if let Some(frame) = self.rx_buffer.pop_front() {
            self.rx_data = frame;
        }
        self.ucsr0a &= !(1 << DOR0);
        if self.rx_buffer.is_empty() {
            self.ucsr0a &= !(1 << RXC0);
        }
        self.refresh_rx_status();
    }

    /// Reflect the front frame's FE0/UPE0/RXB8 status into UCSR0A/UCSR0B.
    /// These bits are valid until the receive buffer (UDR0) is read, per the
    /// datasheet, and always track the frame currently at the front of the
    /// FIFO. When the FIFO is empty there is no current frame, so all three
    /// bits are cleared.
    ///
    /// RXB8 (UCSR0B.bit1) carries the 9th data bit for 9-bit-mode reception.
    /// The datasheet (§24.7.1) instructs firmware to read RXB8 *before* reading
    /// UDR0; mirroring it into UCSR0B as the front frame arrives makes the
    /// "RXB8 → UDR0" read sequence return the same frame's 9th bit.
    fn refresh_rx_status(&mut self) {
        self.ucsr0a &= !((1 << FE0) | (1 << UPE0));
        self.ucsr0b &= !(1 << RXB80);
        if let Some(frame) = self.rx_buffer.front() {
            if frame.frame_error {
                self.ucsr0a |= 1 << FE0;
            }
            if frame.parity_error {
                self.ucsr0a |= 1 << UPE0;
            }
            if frame.bit9 {
                self.ucsr0b |= 1 << RXB80;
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
            // The other bits are reserved in master SPI mode (section 21.8).
            0xC0..=0xC2 if self.ucsr0c >> 6 == 3 => Some(match addr {
                0xC0 => self.ucsr0a & 0xe0,
                0xC1 => self.ucsr0b & 0xf8,
                _ => self.ucsr0c & 0xc7,
            }),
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
                // RXB8 (bit 1) is read-only — it reflects the 9th data bit of
                // the frame at the front of the receive FIFO. Preserve it
                // across firmware writes to UCSR0B.
                let rxb8_preserved = old & (1 << RXB80);
                self.ucsr0b = (value & !(1 << RXB80)) | rxb8_preserved;
                // If RXEN0 was just cleared, flush RX buffer/in-flight frames
                // and clear the RX status flags (RXC0/DOR0/FE0/UPE0) and RXB8.
                if (old ^ value) & (1 << RXEN0) != 0 {
                    self.receiver = Receiver::default();
                }
                if old & (1 << RXEN0 | 1 << TXEN0) == 0 {
                    self.restart_line();
                }
                if old & (1 << RXEN0) != 0 && value & (1 << RXEN0) == 0 {
                    self.rx_buffer.clear();
                    self.rx_pending.clear();
                    self.ucsr0a &= !((1 << RXC0) | (1 << DOR0) | (1 << FE0) | (1 << UPE0));
                    self.ucsr0b &= !(1 << RXB80);
                }
                true
            }
            0xC2 => {
                let old = std::mem::replace(&mut self.ucsr0c, value);
                if (old ^ value) >> 6 != 0 {
                    // This corrupts frames on the wires (section 21.4). mimop drops them.
                    self.restart_line();
                    self.rx_pending.clear();
                    self.tx_shift = None;
                    self.tx_waiting = None;
                    self.spi = None;
                    self.ucsr0a |= 1 << UDRE0;
                }
                true
            }
            0xC4 => {
                self.ubrr0 = (self.ubrr0 & 0x0F00) | value as u16;
                self.phase %= self.period();
                self.ubrr0_programmed = true;
                true
            }
            0xC5 => {
                self.ubrr0 = (self.ubrr0 & 0x00FF) | ((value as u16 & 0x0F) << 8);
                self.phase %= self.period();
                self.ubrr0_programmed = true;
                true
            }
            0xC6 => {
                // UDR0 write: transmit byte. In 9-bit mode UCSR0B.TXB8 (bit 0)
                // becomes the 9th data bit of the outgoing frame. Per the
                // datasheet (§24.6.2) firmware must write TXB8 *before* UDR0.
                //
                // Outside 9-bit mode (UCSZ != 0b111) TXB80 has no on-wire
                // meaning — capturing it would leak a stale control-register
                // bit into `drain_tx_9bit()` output. Only sample TXB80 when
                // the USART is actually configured for 9-bit data.
                let txen = self.ucsr0b & (1 << TXEN0) != 0;
                if txen {
                    let bit9 = self.is_9bit_mode() && (self.ucsr0b & (1 << TXB80) != 0);
                    let value = value & self.data_mask();
                    if !self.tx_busy() {
                        self.transmit((value, bit9));
                    } else if self.ucsr0a & (1 << UDRE0) != 0 {
                        self.tx_waiting = Some((value, bit9));
                        self.ucsr0a &= !(1 << UDRE0);
                    }
                    // A write while the buffer is full is ignored (section 20.11.1).
                }
                true
            }
            _ => false,
        }
    }

    /// Drain TX buffer, returning accumulated bytes. The companion 9th-bit
    /// log is dropped; callers wanting the 9-bit view should use
    /// [`drain_tx_9bit`](AvrUsart::drain_tx_9bit) instead.
    pub fn drain_tx(&mut self) -> Vec<u8> {
        self.tx_bit9_buffer.clear();
        std::mem::take(&mut self.tx_buffer)
    }

    /// Drain TX buffer as 9-bit frames `(byte, bit9)`. Use this when the
    /// caller cares about the TXB8 bit (9-bit / RS-485 protocols).
    ///
    /// `bit9` is only meaningful when the USART was in 9-bit mode
    /// (UCSZ = 0b111) at the time of the UDR0 write — outside 9-bit mode
    /// it is always `false`, regardless of the UCSR0B.TXB80 control bit.
    pub fn drain_tx_9bit(&mut self) -> Vec<(u8, bool)> {
        let bytes = std::mem::take(&mut self.tx_buffer);
        let bits = std::mem::take(&mut self.tx_bit9_buffer);
        bytes.into_iter().zip(bits).collect()
    }
}

impl mimop::state::RestoreState for AvrUsart {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "AvrUsart state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    #[test]
    fn bulk_queued_frames_match_ticks() {
        for control in [0x10, 0x90, 0x94] {
            for filter in [0, 1] {
                let mut bulk = AvrUsart::new();
                bulk.io_write(0xc1, control);
                bulk.io_write(0xc0, filter);
                bulk.io_write(0xc4, 0);
                for byte in 0..6 {
                    assert_eq!(
                        bulk.inject_rx_frame_after(RxFrame {
                            byte,
                            bit9: byte % 2 == 0,
                            frame_error: byte == 0,
                            parity_error: byte == 1,
                        }),
                        RxEnqueue::Accepted
                    );
                }
                let mut slow = bulk.clone();
                for n in [0, 1, 158, 1, 1, 159, 320, 1000] {
                    let got = bulk.advance(n);
                    let mut expected = false;
                    for _ in 0..n {
                        expected |= slow.tick();
                    }
                    assert_eq!(got, expected);
                    assert_eq!(format!("{bulk:?}"), format!("{slow:?}"));
                }
                for _ in 0..3 {
                    bulk.consume_rx();
                    slow.consume_rx();
                    assert_eq!(format!("{bulk:?}"), format!("{slow:?}"));
                }
            }
        }
    }

    use super::*;

    #[test]
    fn default_udre_set() {
        let usart = AvrUsart::new();
        assert!(usart.ucsr0a & (1 << UDRE0) != 0);
    }

    fn send(usart: &mut AvrUsart, byte: u8) {
        assert!(usart.ucsr0a & (1 << UDRE0) != 0);
        usart.io_write(0xC6, byte);
    }
    fn finish_tx(usart: &mut AvrUsart) {
        while usart.tx_shift.is_some() {
            usart.tick();
        }
    }

    #[test]
    fn tx_write_when_enabled() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 0x08); // TXEN0
        send(&mut usart, b'H');
        send(&mut usart, b'i');
        assert!(usart.drain_tx().is_empty());
        finish_tx(&mut usart);
        assert_eq!(usart.drain_tx(), b"Hi");
    }

    /// Sections 20.6.3 and 20.11.1 of the datasheet.
    #[test]
    fn transmission_follows_the_buffer_and_the_shift_register() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC4, 103); // 9600 baud at 16 MHz
        usart.io_write(0xC1, 1 << TXEN0);
        let frame = 16 * 104 * 10;
        let flags = |usart: &AvrUsart| usart.ucsr0a & (1 << UDRE0 | 1 << TXC0);

        send(&mut usart, b'a');
        assert_eq!(flags(&usart), 1 << UDRE0, "moved to the shift register");
        send(&mut usart, b'b');
        assert_eq!(flags(&usart), 0);
        usart.io_write(0xC6, b'x');

        usart.advance(frame - 1);
        assert_eq!((usart.drain_tx(), flags(&usart)), (vec![], 0));
        usart.advance(1);
        assert_eq!(
            (usart.drain_tx(), flags(&usart)),
            (b"a".to_vec(), 1 << UDRE0)
        );
        usart.advance(frame - 1);
        assert_eq!(flags(&usart), 1 << UDRE0);
        usart.advance(1);
        assert_eq!(
            (usart.drain_tx(), flags(&usart)),
            (b"b".to_vec(), 1 << UDRE0 | 1 << TXC0)
        );
    }

    /// Section 20.6.5: pending frames finish after TXEN is cleared.
    #[test]
    fn a_disabled_transmitter_finishes_its_frames() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << TXEN0);
        send(&mut usart, b'a');
        send(&mut usart, b'b');
        usart.io_write(0xC1, 0);
        usart.io_write(0xC6, b'c');
        finish_tx(&mut usart);
        assert_eq!(usart.drain_tx(), b"ab");
    }

    #[test]
    fn transmit_interrupts_follow_their_flags() {
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, 1 << TXEN0 | 1 << TXCIE0);
        assert_eq!(usart.pending_vector(), None);
        assert_eq!(usart.next_irq_event_in(), u64::MAX);
        send(&mut usart, b'a');
        let frame = usart.frame_cycles();
        assert_eq!(usart.next_irq_event_in(), frame);
        usart.advance(frame);
        assert_eq!(usart.pending_vector(), Some(USART_TX_VECT));
        usart.io_write(0xC1, 1 << TXEN0 | 1 << TXCIE0 | 1 << UDRIE0);
        assert_eq!(usart.pending_vector(), Some(USART_UDRE_VECT));
        usart.enter_irq(USART_UDRE_VECT);
        assert_eq!(usart.pending_vector(), Some(USART_UDRE_VECT));
        usart.io_write(0xC1, 1 << TXEN0 | 1 << TXCIE0);
        usart.enter_irq(USART_TX_VECT);
        assert!(!usart.irq_pending());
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
        finish_tx(&mut usart);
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
        // Only RX_CAPACITY bytes are retained, in order; the rest are dropped.
        let mut out = Vec::new();
        while usart.ucsr0a & (1 << RXC0) != 0 {
            out.push(usart.io_read(0xC6).unwrap());
            usart.consume_rx();
        }
        let expected: Vec<u8> = b"1234".iter().take(RX_CAPACITY).copied().collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn three_unread_bytes_then_fourth_overruns() {
        // The buffer holds two characters and the shift register a third, which
        // the next start bit overwrites (section 20.7.4).
        let mut usart = rx_enabled();
        usart.inject_rx(b'1');
        usart.inject_rx(b'2');
        usart.inject_rx(b'3');
        assert_eq!(usart.ucsr0a & (1 << DOR0), 0, "no overrun with three");
        usart.inject_rx(b'4');
        assert!(usart.ucsr0a & (1 << DOR0) != 0, "the fourth is lost");
        let mut out = Vec::new();
        while usart.ucsr0a & (1 << RXC0) != 0 {
            out.push(usart.io_read(0xC6).unwrap());
            usart.consume_rx();
        }
        assert_eq!(out, b"123");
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
        for b in 0..RX_CAPACITY as u8 {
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
            bit9: false,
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
            bit9: false,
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
            bit9: false,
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
    fn timed_rx_rejected_until_ubrr0_is_programmed() {
        // [WF-E follow-up] A legal init order is "RXEN0 first, UBRR0
        // second". Pacing that window off UBRR0's reset value of 0 means
        // 16 cycles/bit — 1 Mbaud, 104× a 9600-baud firmware's intent — and
        // the 2-deep receive buffer turns the burst into a silent DOR0
        // drop. Refuse explicitly instead, so the host can say why.
        let mut usart = rx_enabled();
        assert_eq!(
            usart.inject_rx_after_frame(b'Q'),
            RxEnqueue::BaudUnconfigured
        );
        assert_eq!(usart.pending_rx_len(), 0, "nothing may reach the wire");
        for _ in 0..10_000 {
            usart.tick();
        }
        assert_eq!(usart.ucsr0a & (1 << RXC0), 0, "no byte received");
        assert_eq!(
            usart.ucsr0a & (1 << DOR0),
            0,
            "an explicit refusal must not look like a hardware overrun"
        );

        // Once firmware programs the baud generator, the same push lands.
        usart.io_write(0xC4, 103); // 9600 baud @ 16 MHz
        usart.io_write(0xC5, 0);
        assert_eq!(usart.inject_rx_after_frame(b'Q'), RxEnqueue::Accepted);
        // Pins the "104×" in the comment above: reset-value pacing would
        // have been 16 cycles/bit against this firmware's 1664.
        assert_eq!(usart.rx_frame_cycles() / (16 * 10), 104);
    }

    #[test]
    fn explicit_ubrr0_zero_is_a_configured_baud_rate() {
        // UBRR0 = 0 is a legal 1 Mbaud setting, not just the reset value —
        // the refusal above keys off "has firmware written UBRR0?", never
        // off the register being zero.
        let mut usart = rx_enabled();
        usart.io_write(0xC4, 0);
        usart.io_write(0xC5, 0);
        assert_eq!(usart.inject_rx_after_frame(b'F'), RxEnqueue::Accepted);
        assert_eq!(usart.rx_frame_cycles(), 16 * 10);
    }

    #[test]
    fn rx_baud_override_paces_without_programmed_ubrr0() {
        // The override is the escape hatch for both the unconfigured case
        // and for a fixture that wants a cadence of its own: it makes the
        // arrival rate a property of the scenario, not of the firmware.
        let mut usart = rx_enabled();
        usart.set_rx_baud_override(Some(9600));
        assert_eq!(usart.rx_baud_override(), Some(9600));
        // 10 bits @ 9600 baud @ 16 MHz.
        assert_eq!(usart.rx_frame_cycles(), 16_000_000 * 10 / 9600);
        assert_eq!(usart.inject_rx_after_frame(b'Z'), RxEnqueue::Accepted);

        let frame = usart.rx_frame_cycles();
        for _ in 0..(frame - 1) {
            assert!(!usart.tick(), "delivered before the override frame time");
        }
        assert!(usart.tick(), "must commit exactly on the override boundary");
        assert_eq!(usart.io_read(0xC6), Some(b'Z'));
    }

    #[test]
    fn rx_baud_override_wins_over_ubrr0_and_is_reversible() {
        let mut usart = rx_enabled();
        usart.io_write(0xC4, 103); // 9600 baud
        usart.io_write(0xC5, 0);
        let register_frame = usart.frame_cycles();
        assert_eq!(usart.rx_frame_cycles(), register_frame);

        usart.set_rx_baud_override(Some(115_200));
        assert_eq!(usart.rx_frame_cycles(), 16_000_000 * 10 / 115_200);
        assert_ne!(usart.rx_frame_cycles(), register_frame);
        // The register-derived frame time itself is untouched: the override
        // is a property of the RX wire, not of the baud generator.
        assert_eq!(usart.frame_cycles(), register_frame);

        usart.set_rx_baud_override(None);
        assert_eq!(usart.rx_frame_cycles(), register_frame);
        // A zero override is ignored rather than dividing by zero.
        usart.set_rx_baud_override(Some(0));
        assert_eq!(usart.rx_baud_override(), None);
        assert_eq!(usart.rx_frame_cycles(), register_frame);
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

    // === 9-bit RX (RXB8) ===

    /// Helper: enable RX and switch to 9-bit data mode (UCSZ02 + UCSZ01 + UCSZ00).
    fn rx_enabled_9bit() -> AvrUsart {
        let mut usart = AvrUsart::new();
        // UCSR0B: RXEN0 + UCSZ02
        usart.io_write(0xC1, (1 << RXEN0) | (1 << UCSZ02));
        // UCSR0C: keep async/no-parity/1-stop (= 0x00 for those fields)
        //   plus UCSZ01 (bit 2) + UCSZ00 (bit 1) = 0x06.
        usart.io_write(0xC2, 0x06);
        assert!(usart.is_9bit_mode(), "fixture should select 9-bit mode");
        usart
    }

    #[test]
    fn rxb8_reflects_front_frame_bit9() {
        let mut usart = rx_enabled_9bit();
        usart.inject_rx_9bit(b'A', true);
        // RXB8 (UCSR0B.bit1) is set before UDR0 is read.
        assert!(
            usart.io_read(0xC1).unwrap() & (1 << RXB80) != 0,
            "RXB8 set for 9-bit frame with bit9=1"
        );
        assert_eq!(usart.io_read(0xC6), Some(b'A'));
    }

    #[test]
    fn rxb8_clears_for_bit9_zero_frame() {
        let mut usart = rx_enabled_9bit();
        usart.inject_rx_9bit(b'B', false);
        assert_eq!(
            usart.io_read(0xC1).unwrap() & (1 << RXB80),
            0,
            "RXB8 clear for 9-bit frame with bit9=0"
        );
    }

    #[test]
    fn rxb8_updates_as_front_frame_changes() {
        // Two frames buffered: RXB8 first reflects the front, then the next
        // after the front is consumed.
        let mut usart = rx_enabled_9bit();
        usart.inject_rx_9bit(b'X', true);
        usart.inject_rx_9bit(b'Y', false);
        assert!(usart.io_read(0xC1).unwrap() & (1 << RXB80) != 0);
        usart.consume_rx(); // advance to 'Y'
        assert_eq!(usart.io_read(0xC1).unwrap() & (1 << RXB80), 0);
    }

    #[test]
    fn rxb8_clears_when_buffer_empty() {
        let mut usart = rx_enabled_9bit();
        usart.inject_rx_9bit(b'Z', true);
        usart.consume_rx();
        assert_eq!(
            usart.io_read(0xC1).unwrap() & (1 << RXB80),
            0,
            "RXB8 cleared once FIFO is empty"
        );
    }

    #[test]
    fn rxb8_preserved_across_ucsr0b_writes() {
        // Firmware reads UCSR0B (snapshotting RXB8) then writes it back with
        // the same value, expecting RXB8 to remain valid for the subsequent
        // UDR0 read.
        let mut usart = rx_enabled_9bit();
        usart.inject_rx_9bit(b'M', true);
        let snap = usart.io_read(0xC1).unwrap();
        usart.io_write(0xC1, snap); // write-back of the same value
        assert!(
            usart.io_read(0xC1).unwrap() & (1 << RXB80) != 0,
            "RXB8 must be preserved across firmware write-back of UCSR0B"
        );
    }

    // === 9-bit TX (TXB8) ===

    #[test]
    fn txb8_captured_into_tx_frame() {
        let mut usart = AvrUsart::new();
        // Enable TX + 9-bit data mode.
        usart.io_write(0xC1, (1 << TXEN0) | (1 << UCSZ02));
        usart.io_write(0xC2, 0x06);
        // Frame 1: TXB8=1, byte=0xA5.
        usart.io_write(0xC1, (1 << TXEN0) | (1 << UCSZ02) | (1 << TXB80));
        usart.io_write(0xC6, 0xA5);
        // Frame 2: TXB8=0, byte=0x5A.
        usart.io_write(0xC1, (1 << TXEN0) | (1 << UCSZ02));
        usart.io_write(0xC6, 0x5A);
        finish_tx(&mut usart);
        let frames = usart.drain_tx_9bit();
        assert_eq!(frames, vec![(0xA5, true), (0x5A, false)]);
    }

    #[test]
    fn txb8_ignored_in_8bit_mode() {
        // [P2 regression] In 8-bit mode (UCSZ != 0b111) the TXB80 bit in
        // UCSR0B has no on-wire meaning. A stray 1 in TXB80 must not leak
        // into the 9-bit drain output as `bit9=true`.
        let mut usart = AvrUsart::new();
        // 8-bit mode (default UCSR0C=0x06, UCSZ02=0): write TXEN0 + TXB80=1.
        usart.io_write(0xC1, (1 << TXEN0) | (1 << TXB80));
        assert!(!usart.is_9bit_mode(), "fixture should remain in 8-bit mode");
        usart.io_write(0xC6, 0xAA);
        finish_tx(&mut usart);
        let frames = usart.drain_tx_9bit();
        assert_eq!(
            frames,
            vec![(0xAA, false)],
            "TXB80 must be ignored when not in 9-bit mode"
        );
    }

    #[test]
    fn txb8_captured_only_when_mode_switches_to_9bit() {
        // Sanity: switching from 8-bit to 9-bit mode begins capturing TXB80.
        let mut usart = AvrUsart::new();
        // 8-bit frame first with TXB80=1: bit9 must be false.
        usart.io_write(0xC1, (1 << TXEN0) | (1 << TXB80));
        usart.io_write(0xC6, 0x11);
        // Switch to 9-bit mode: TXB80 still set, UCSZ02 set, UCSZ0[1:0] = 0b11.
        usart.io_write(0xC1, (1 << TXEN0) | (1 << UCSZ02) | (1 << TXB80));
        usart.io_write(0xC2, 0x06);
        usart.io_write(0xC6, 0x22);
        finish_tx(&mut usart);
        let frames = usart.drain_tx_9bit();
        assert_eq!(frames, vec![(0x11, false), (0x22, true)]);
    }

    #[test]
    fn drain_tx_drops_bit9_log() {
        // 8-bit drain_tx still works; using it discards the 9-bit log so a
        // subsequent drain_tx_9bit returns an empty vec.
        let mut usart = AvrUsart::new();
        usart.io_write(0xC1, (1 << TXEN0) | (1 << UCSZ02) | (1 << TXB80));
        usart.io_write(0xC2, 0x06);
        usart.io_write(0xC6, b'Q');
        finish_tx(&mut usart);
        let bytes = usart.drain_tx();
        assert_eq!(bytes, b"Q");
        assert!(usart.drain_tx_9bit().is_empty());
    }

    // === MPCM0 (Multi-Processor Communication Mode) ===

    #[test]
    fn mpcm0_passes_address_frame() {
        let mut usart = rx_enabled_9bit();
        usart.io_write(0xC0, 1 << MPCM0); // enable MPCM0
        assert!(usart.mpcm0(), "MPCM0 should be set");
        usart.inject_rx_9bit(0x42, true); // address frame
        assert!(
            usart.ucsr0a & (1 << RXC0) != 0,
            "RXC0 should set for MPCM0 address frame"
        );
        assert_eq!(usart.io_read(0xC6), Some(0x42));
    }

    #[test]
    fn mpcm0_drops_data_frame() {
        let mut usart = rx_enabled_9bit();
        usart.io_write(0xC0, 1 << MPCM0);
        usart.inject_rx_9bit(0x33, false); // data frame
        assert_eq!(
            usart.ucsr0a & (1 << RXC0),
            0,
            "RXC0 must not set for MPCM0 data frame"
        );
        // No frame buffered, so consume_rx is a no-op on the receive side.
        usart.consume_rx();
    }

    #[test]
    fn mpcm0_off_passes_all_frames() {
        let mut usart = rx_enabled_9bit();
        // MPCM0 = 0: 9-bit data frames are all accepted regardless of bit9.
        usart.inject_rx_9bit(0x11, false);
        usart.inject_rx_9bit(0x22, true);
        let mut out = Vec::new();
        while usart.ucsr0a & (1 << RXC0) != 0 {
            out.push(usart.io_read(0xC6).unwrap());
            usart.consume_rx();
        }
        assert_eq!(out, vec![0x11, 0x22]);
    }

    #[test]
    fn mpcm0_drop_reports_not_committed_from_tick() {
        // [P2 regression] tick() must return committed=false when the
        // in-flight frame is dropped by the MPCM0 address filter — otherwise
        // callers using the tick() return value to detect "frame received"
        // see a false positive.
        let mut usart = rx_enabled_9bit();
        usart.io_write(0xC0, 1 << MPCM0);
        usart.io_write(0xC4, 0);
        usart.io_write(0xC5, 0);
        let frame = usart.frame_cycles();
        usart.inject_rx_frame_after(RxFrame::ok9(0x55, false)); // data frame
        let mut any_committed = false;
        for _ in 0..frame {
            if usart.tick() {
                any_committed = true;
            }
        }
        assert!(
            !any_committed,
            "tick() must report committed=false when MPCM0 drops the data frame"
        );
        assert_eq!(usart.ucsr0a & (1 << RXC0), 0);
    }

    #[test]
    fn mpcm0_address_frame_reports_committed_from_tick() {
        // Sanity counterpart: address frame must still surface committed=true.
        let mut usart = rx_enabled_9bit();
        usart.io_write(0xC0, 1 << MPCM0);
        usart.io_write(0xC4, 0);
        usart.io_write(0xC5, 0);
        let frame = usart.frame_cycles();
        usart.inject_rx_frame_after(RxFrame::ok9(0xAB, true)); // address frame
        let mut committed = false;
        for _ in 0..frame {
            if usart.tick() {
                committed = true;
            }
        }
        assert!(committed, "address frame must commit");
        assert!(usart.ucsr0a & (1 << RXC0) != 0);
    }

    #[test]
    fn overrun_drop_reports_not_committed_from_tick() {
        // [P2 regression] FIFO-overrun drop must also surface as
        // committed=false from tick().
        let mut usart = rx_enabled();
        usart.io_write(0xC4, 0);
        usart.io_write(0xC5, 0);
        // Fill the FIFO synchronously to capacity.
        for &b in b"012" {
            usart.inject_rx(b);
        }
        // Queue one more frame in flight; it must be dropped on commit (DOR0).
        let frame = usart.frame_cycles();
        usart.inject_rx_after_frame(b'3');
        let mut any_committed = false;
        for _ in 0..frame {
            if usart.tick() {
                any_committed = true;
            }
        }
        assert!(
            !any_committed,
            "tick() must report committed=false when the frame is dropped by overrun"
        );
        assert!(
            usart.ucsr0a & (1 << DOR0) != 0,
            "DOR0 must be set for the overrun drop"
        );
    }

    #[test]
    fn mpcm0_address_then_disable_filter() {
        // Typical workflow: arrive in MPCM0, accept address, then firmware
        // clears MPCM0 to accept the subsequent data frames.
        let mut usart = rx_enabled_9bit();
        usart.io_write(0xC0, 1 << MPCM0);
        usart.inject_rx_9bit(0xAA, true); // address — accepted
        usart.consume_rx();
        // Clear MPCM0 to receive data payload.
        usart.io_write(0xC0, 0);
        assert!(!usart.mpcm0());
        usart.inject_rx_9bit(0xDD, false); // data — now accepted
        assert!(usart.ucsr0a & (1 << RXC0) != 0);
        assert_eq!(usart.io_read(0xC6), Some(0xDD));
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
            let expected: Vec<u8> = bytes.iter().take(RX_CAPACITY).copied().collect();
            let mut out = Vec::new();
            while usart.ucsr0a & (1 << RXC0) != 0 {
                out.push(usart.io_read(0xC6).unwrap());
                usart.consume_rx();
            }
            prop_assert_eq!(out, expected);
            if bytes.len() > RX_CAPACITY {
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

#[cfg(test)]
mod line_config_contract_tests {
    use super::*;
    use mimop::board_io::UartParity;

    #[test]
    fn programmed_bit_time_and_override_are_exact() {
        let mut usart = AvrUsart::new();
        assert_eq!(usart.tx_line_config(), None);
        usart.io_write(0xC4, 103);
        let tx = usart.tx_line_config().unwrap();
        assert_eq!(
            (
                tx.bit_ticks_num,
                tx.bit_ticks_den,
                tx.data_bits,
                tx.parity,
                tx.stop_bits
            ),
            (1664, 1, 8, UartParity::None, 1)
        );
        assert_eq!(tx.bit_ticks_num * 10, usart.frame_cycles());
        usart.io_write(0xC2, 0x3e);
        let tx = usart.tx_line_config().unwrap();
        assert_eq!(
            (tx.data_bits, tx.parity, tx.stop_bits),
            (8, UartParity::Odd, 2)
        );
        usart.set_rx_baud_override(Some(9600));
        let rx = usart.rx_line_config().unwrap();
        assert_eq!((rx.bit_ticks_num, rx.bit_ticks_den), (SYS_CLK_HZ, 9600));
    }
}
