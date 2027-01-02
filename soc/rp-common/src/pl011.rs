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
//! - UARTRSR/UARTECR (0x004): Receive status / error clear (OE)
//! - UARTFR (0x018): Flag register (TXFE, RXFF, TXFF, RXFE, BUSY)
//! - UARTIBRD (0x024): Integer baud rate divisor
//! - UARTFBRD (0x028): Fractional baud rate divisor
//! - UARTLCR_H (0x02C): Line control (word length, FIFO enable, etc.)
//! - UARTCR (0x030): Control register (UARTEN, TXE, RXE)
//! - UARTIFLS (0x034): FIFO interrupt thresholds
//! - UARTIMSC (0x038): Interrupt mask
//! - UARTRIS (0x03C): Raw interrupt status
//! - UARTMIS (0x040): Masked interrupt status
//! - UARTICR (0x044): Interrupt clear
//! - UARTDMACR (0x048): DMA control
//!
//! # Baud-rate paced receive
//!
//! Besides the immediate [`Uart::inject_rx`] test/replay path, the model
//! offers a *paced* receive path ([`Uart::enqueue_rx_paced`]) that places
//! bytes "on the wire" and delivers them into the RX FIFO one frame time
//! apart, derived from the firmware-programmed baud divisors. All pacing
//! state is expressed in virtual ticks — no wall clock is involved, so a
//! replay of the same (tick, byte) push sequence produces a byte-identical
//! commit trace regardless of how the host partitions execution slices.
use mimop::uart_line::{FrameTiming, RxLine};
use std::collections::VecDeque;

use crate::{DreqSource, InterruptSource, MmioRegisterBlock};

/// PL011 baud reference clock (`clk_peri`) in Hz.
///
/// Legacy default for users that do not supply a peripheral clock.
pub const UART_REF_CLK_HZ: u64 = 48_000_000;

/// Default system clock used for wire-time → tick conversion.
///
/// Matches the RP2040 default (125 MHz). SoCs running at another frequency
/// (RP2350: 150 MHz) construct via [`Uart::with_sys_clk_hz`].
pub const DEFAULT_SYS_CLK_HZ: u64 = 125_000_000;

/// Maximum number of bytes that may be in flight on the virtual RX wire.
///
/// 512 = 16 × the 32-entry PL011 RX FIFO. Deep enough that an interactive
/// paste is never chopped up by the emulator, shallow enough that a runaway
/// producer cannot build a multi-second virtual-time arrival tail (which a
/// *paused* emulator would hold indefinitely).
pub const RX_PENDING_CAP: usize = 512;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Uart {
    tx_fifo: VecDeque<u8>,
    tx_shift: Option<(u8, u64)>,
    tx_output: Vec<u8>,
    tx_frame_phase_acc: u64,
    tx_wire_enabled: bool,
    // Cache: refresh_wire_state derives this from UART control registers.
    #[serde(skip)]
    tx_capacity_cached: usize,
    // Cache of rx_capacity(): UARTFR is polled in tight loops, so its read
    // compares against a stored depth rather than re-deriving it from FEN.
    #[serde(skip)]
    rx_capacity_cached: usize,
    // Cache: refresh_wire_state derives this from the in-flight wire state.
    #[serde(skip)]
    next_wire_due: u64,
    rt_due: Option<u64>,
    ifls: u32,
    dmacr: u32,
    rx_fifo: VecDeque<u16>,
    cr: u32,
    lcr_h: u32,
    ibrd: u32,
    fbrd: u32,
    /// Divisor in 1/64 latched by the last UARTLCR_H write (RP2040 §4.2.7, SDK listing).
    divisor: u32,
    ilpr: u32,
    imsc: u32,
    ris: u32,
    n_cts: bool,
    /// Receive status register (sticky FE/PE/BE/OE).
    rsr: u32,
    /// UARTDR[11] (OE), which is *not* sticky — see [`Uart::dr_error_bits`].
    /// Set when a byte is dropped by a full RX FIFO, cleared as soon as the
    /// FIFO has room again.
    dr_oe: bool,
    /// System clock in Hz — the unit of the `Tick` values handed to
    /// [`Uart::enqueue_rx_paced`] / [`Uart::commit_due_rx`].
    sys_clk_hz: u64,
    ref_clk_hz: u64,
    // Host diagnostic: records whether an observation bypassed wire timing.
    host_drain_bypassed_wire: bool,
    /// Bytes on the virtual RX wire, ordered by absolute commit tick.
    rx_pending: VecDeque<PendingRx>,
    /// RXD, once something outside the chip has driven it.
    rx_line: Option<RxLine>,
    /// Sub-tick remainder carried between consecutive paced enqueues so a
    /// long back-to-back burst accumulates zero rounding drift.
    rx_frame_phase_acc: u64,
    /// Test/replay override: pace RX at this baud instead of the
    /// firmware-programmed divisors. `None` (default) = use the registers.
    rx_baud_override: Option<u32>,
}

/// A byte in flight on the RX wire, committed to the RX FIFO at `due`.
///
/// `due` is an absolute virtual tick frozen at enqueue time: the frame is
/// already on the wire, so a later reprogramming of UARTIBRD/UARTFBRD must
/// not retime it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PendingRx {
    frame: u16,
    due: u64,
}

/// Outcome of [`Uart::enqueue_rx_paced`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RxEnqueue {
    /// Byte accepted; it lands in the RX FIFO at tick `due`.
    Accepted { due: u64 },
    /// UARTEN or CR.RXE is clear — the receiver is off, so the byte is
    /// dropped exactly as it would be on real hardware.
    ReceiverDisabled,
    /// IBRD = FBRD = 0: the baud generator is not programmed (PL011 spec
    /// leaves the divisor undefined). Dropped rather than guessing a baud.
    BaudUnconfigured,
    /// The wire queue is at [`RX_PENDING_CAP`]; `retry_tick` is a future tick because
    /// replay can precede the SoC step that commits the oldest byte.
    QueueFull { retry_tick: u64 },
}

impl Default for Uart {
    fn default() -> Self {
        Self {
            tx_fifo: VecDeque::new(),
            tx_shift: None,
            tx_output: Vec::new(),
            tx_frame_phase_acc: 0,
            tx_wire_enabled: true,
            tx_capacity_cached: TX_FIFO_SIZE,
            rx_capacity_cached: 1,
            next_wire_due: u64::MAX,
            rt_due: None,
            ifls: 0x12,
            dmacr: 0,
            rx_fifo: VecDeque::new(),
            cr: 0,
            lcr_h: 0,
            ibrd: 0,
            fbrd: 0,
            divisor: 0,
            ilpr: 0,
            imsc: 0,
            ris: 0,
            n_cts: false,
            rsr: 0,
            dr_oe: false,
            sys_clk_hz: DEFAULT_SYS_CLK_HZ,
            ref_clk_hz: UART_REF_CLK_HZ,
            host_drain_bypassed_wire: false,
            rx_pending: VecDeque::new(),
            rx_line: None,
            rx_frame_phase_acc: 0,
            rx_baud_override: None,
        }
    }
}

const CR_LBE: u32 = 1 << 7;

// Flag register bits
const FR_TXFE: u32 = 1 << 7; // TX FIFO empty
const FR_BUSY: u32 = 8;
const FR_RXFF: u32 = 1 << 6; // RX FIFO full
const FR_TXFF: u32 = 1 << 5; // TX FIFO full
const FR_RXFE: u32 = 1 << 4; // RX FIFO empty

// Interrupt bits
const INT_TX: u32 = 1 << 5; // TX interrupt
const INT_RX: u32 = 1 << 4; // RX interrupt
const INT_RT: u32 = 1 << 6;
const INT_OE: u32 = 1 << 10; // Overrun error interrupt (OEIS/OEIM/OEIC)

// UARTRSR bits (also mirrored into UARTDR[11:8] on read)
const RSR_OE: u32 = 1 << 3; // Overrun error
const DR_OE: u32 = 1 << 11; // Overrun error, as reported in UARTDR

// UARTLCR_H bits
const LCR_H_PEN: u32 = 1 << 1; // Parity enable
const LCR_H_FEN: u32 = 1 << 4;
const LCR_H_STP2: u32 = 1 << 3; // Two stop bits
const LCR_H_WLEN_SHIFT: u32 = 5; // Word length: 5 + WLEN data bits

const TX_FIFO_SIZE: usize = 32;
const RX_FIFO_SIZE: usize = 32;
/// UARTPERIPHID0-3, UARTPCELLID0-3.
const ID: [u32; 8] = [0x11, 0x10, 0x34, 0, 0x0d, 0xf0, 0x05, 0xb1];

impl Uart {
    pub fn defer(&mut self, now: u64, ticks: u64) {
        if let Some((_, due)) = &mut self.tx_shift {
            *due = due.saturating_add(ticks);
        }
        if let Some(due) = &mut self.rt_due {
            *due = due.saturating_add(ticks);
        }
        while self
            .rx_pending
            .front()
            .is_some_and(|frame| frame.due < now.saturating_add(ticks))
        {
            self.rx_pending.pop_front();
            self.missed_rx();
        }
        if let Some(line) = &mut self.rx_line
            && line
                .due()
                .is_some_and(|due| due < now.saturating_add(ticks))
        {
            line.abort();
            self.missed_rx();
        }
        self.refresh_wire_state();
    }
    /// Rebuild wire scheduling caches from restored registers and queues.
    pub fn restore_caches(&mut self) {
        self.refresh_wire_state();
    }

    /// Reject impossible queue sizes before resuming execution.
    pub fn valid_saved_state(&self) -> bool {
        self.tx_fifo.len() <= TX_FIFO_SIZE
            // Clearing FEN preserves queued frames, so restored depth can exceed rx_capacity().
            && self.rx_fifo.len() <= RX_FIFO_SIZE
            && self.rx_fifo.iter().all(|frame| *frame & !0x7ff == 0)
            && self.rx_pending.len() <= RX_PENDING_CAP
            && self
                .rx_pending
                .iter()
                .all(|pending| pending.frame & !0x7ff == 0)
            && self.rx_line.iter().all(RxLine::is_valid)
            && self.sys_clk_hz != 0
            && self.ref_clk_hz != 0
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Construct with an explicit system clock (the unit of the ticks used
    /// by the paced RX path). RP2040: 125 MHz (the default), RP2350: 150 MHz.
    pub fn with_sys_clk_hz(sys_clk_hz: u64) -> Self {
        Self {
            sys_clk_hz,
            // SoCs using the clock-specific constructor opt in when their
            // tick loop services the transmitter's due events.
            tx_wire_enabled: false,
            ..Self::default()
        }
    }

    pub fn with_tx_wire_enabled(mut self) -> Self {
        self.tx_wire_enabled = true;
        self.refresh_wire_state();
        self
    }

    /// System clock in Hz assumed by the paced RX path.
    pub fn sys_clk_hz(&self) -> u64 {
        self.sys_clk_hz
    }

    pub fn set_ref_clk_hz(&mut self, hz: u64) {
        self.ref_clk_hz = hz;
        self.refresh_wire_state();
    }

    pub fn host_drain_bypassed_wire(&self) -> bool {
        self.host_drain_bypassed_wire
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
        self.tx_fifo.len() < self.tx_capacity_cached
    }

    pub fn tx_dma_enabled(&self) -> bool {
        self.dmacr & 2 != 0
    }
    pub fn rx_dma_enabled(&self) -> bool {
        self.dmacr & 1 != 0
    }

    fn rx_capacity(&self) -> usize {
        if self.lcr_h & LCR_H_FEN != 0 {
            RX_FIFO_SIZE
        } else {
            1
        }
    }

    fn tx_capacity(&self) -> usize {
        // Pre-init host drains preserve bytes written before firmware starts
        // the one-deep transmitter.
        if !self.tx_wire_enabled
            || !self.is_enabled()
            || !self.is_tx_enabled()
            || self.divisor == 0
            || self.lcr_h & LCR_H_FEN != 0
        {
            TX_FIFO_SIZE
        } else {
            1
        }
    }

    pub fn n_rts(&self) -> bool {
        if self.cr & (1 << 14) != 0 {
            self.rx_fifo.len() >= self.rx_threshold()
        } else {
            self.cr & (1 << 11) == 0
        }
    }
    pub fn set_n_cts(&mut self, high: bool) {
        if self.cr & CR_LBE == 0 && self.n_cts != high {
            self.n_cts = high;
            self.ris |= 2;
            self.refresh_wire_state();
        }
    }
    fn can_send(&self) -> bool {
        self.cr & (1 << 15) == 0 || !self.n_cts
    }
    pub(crate) fn finishing(&self, now: u64) -> Option<u8> {
        self.tx_shift
            .filter(|x| x.1 <= now && self.cr & CR_LBE == 0)
            .map(|x| x.0)
    }
    pub(crate) fn receive_wire(&mut self, byte: u8, now: u64) {
        if self.is_enabled() && self.is_rx_enabled() && self.commit_rx_frame(byte.into()) {
            if let Some((n, d)) = self.rx_bits_ticks_ratio(32) {
                self.rt_due = Some(now.saturating_add((n / d).max(1)));
                self.ris &= !INT_RT;
            }
            self.refresh_wire_state();
        }
    }
    fn computed_wire_due(&self) -> u64 {
        let rx = self.rx_pending.front().map_or(u64::MAX, |p| p.due);
        let line = self.rx_line.as_ref().and_then(RxLine::due);
        let rx = rx.min(line.unwrap_or(u64::MAX));
        let tx = if !self.tx_wire_enabled {
            u64::MAX
        } else if let Some((_, due)) = self.tx_shift {
            due
        } else if self.is_enabled()
            && self.is_tx_enabled()
            && self.can_send()
            && !self.tx_fifo.is_empty()
            && self.divisor != 0
        {
            // An idle transmitter with queued data starts at the next service tick.
            0
        } else {
            u64::MAX
        };
        rx.min(tx).min(self.rt_due.unwrap_or(u64::MAX))
    }

    fn refresh_wire_state(&mut self) {
        if self.cr & CR_LBE != 0 && self.n_cts != self.n_rts() {
            self.n_cts = self.n_rts();
            self.ris |= 2;
        }
        self.tx_capacity_cached = self.tx_capacity();
        self.rx_capacity_cached = self.rx_capacity();
        self.next_wire_due = self.computed_wire_due();
    }

    /// Earliest RX, TX, or receive-timeout transition, or `u64::MAX` when idle.
    pub fn next_wire_due(&self) -> u64 {
        debug_assert_eq!(self.next_wire_due, self.computed_wire_due());
        self.next_wire_due
    }

    fn threshold(&self, select: u32) -> usize {
        if self.lcr_h & LCR_H_FEN == 0 {
            return 1;
        }
        match select & 7 {
            0 => 4,
            1 => 8,
            2 => 16,
            3 => 24,
            _ => 28,
        }
    }

    fn rx_threshold(&self) -> usize {
        self.threshold((self.ifls >> 3) & 7)
    }
    fn tx_threshold(&self) -> usize {
        self.threshold(self.ifls & 7)
    }

    fn update_rx_irq(&mut self) {
        if self.rx_fifo.len() < self.rx_threshold() || self.rx_fifo.is_empty() {
            self.ris &= !INT_RX;
        } else {
            self.ris |= INT_RX;
        }
    }

    /// Read a UART register. `offset` is relative to UART base.
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0x000 => {
                // UARTDR: read from RX FIFO (non-destructive read for register read)
                // Actual FIFO pop happens on read — but we need &mut self for that.
                // This read just peeks; the &mut version is read_dr().
                u32::from(self.rx_fifo.front().copied().unwrap_or(0)) | self.dr_error_bits()
            }
            0x004 => self.rsr,
            0x018 => {
                // UARTFR
                let mut flags = u32::from(!self.n_cts);
                if self.tx_shift.is_some() || !self.tx_fifo.is_empty() {
                    flags |= FR_BUSY;
                }
                if self.tx_fifo.is_empty() {
                    flags |= FR_TXFE;
                }
                if self.tx_fifo.len() >= self.tx_capacity() {
                    flags |= FR_TXFF;
                }
                if self.rx_fifo.is_empty() {
                    flags |= FR_RXFE;
                }
                debug_assert_eq!(self.rx_capacity_cached, self.rx_capacity());
                if self.rx_fifo.len() >= self.rx_capacity_cached {
                    flags |= FR_RXFF;
                }
                flags
            }
            0x020 => self.ilpr,
            0x024 => self.ibrd,
            0x028 => self.fbrd,
            0x02C => self.lcr_h,
            0x030 => self.cr,
            0x034 => self.ifls,
            0x038 => self.imsc,
            0x03C => self.ris,
            0x040 => self.ris & self.imsc, // MIS = RIS & IMSC
            0x048 => self.dmacr,
            0xfe0..=0xffc if offset & 3 == 0 => ID[(offset as usize - 0xfe0) / 4],
            _ => 0,
        }
    }

    /// Read UARTDR, popping from RX FIFO.
    ///
    /// UARTDR bits 10:8 belong to the FIFO character; bit 11 follows the
    /// receiver's overrun latch (PL011 TRM, UARTDR and UARTRSR/UARTECR).
    pub fn read_dr(&mut self) -> u32 {
        // Sample the error bits *before* the pop, then let the pop clear
        // them. The read that drains a full FIFO is the only read that can
        // report the overrun (sampling after would already see a free
        // slot), and the slot it frees is exactly what the TRM says clears
        // DR[11] for every read after it.
        let errors = self.dr_error_bits();
        let frame = u32::from(self.rx_fifo.pop_front().unwrap_or(0));
        self.rsr |= (frame >> 8) & 7;
        if self.rx_fifo.len() < self.rx_capacity() {
            self.dr_oe = false;
        }
        self.update_rx_irq();
        if self.rx_fifo.is_empty() {
            self.rt_due = None;
            self.ris &= !INT_RT;
        }
        self.refresh_wire_state();
        frame | errors
    }

    /// Receive error bits as reported in UARTDR[11:8].
    ///
    /// The overrun condition is a property of the receiver rather than of
    /// an individual FIFO entry, so it is not stored per byte — but it is
    /// deliberately *not* read out of `rsr` either, because the two OE bits
    /// have different lifetimes:
    ///
    /// - UARTRSR[3] (OE) is sticky: "cleared to 0 by a write to UARTECR"
    ///   (PL011 TRM, UARTRSR/UARTECR).
    /// - UARTDR[11] (OE) is not: "cleared to 0 once there is an empty space
    ///   in the FIFO and a new character can be written to it" (PL011 TRM,
    ///   UARTDR).
    ///
    /// The driver idiom this protects is the per-byte error check,
    /// `if (uart->dr & (1u << 11)) error();`, which never writes UARTECR —
    /// so anything derived from `rsr` stays latched for the whole session.
    /// Mirroring `rsr` outright flagged every later byte; mirroring it
    /// *while the FIFO is full* still flags a clean byte every time a paced
    /// burst refills the FIFO to capacity, which under paced receive happens
    /// continuously while firmware drains a paste. Hence a separate
    /// non-sticky latch, set only by an actual drop
    /// ([`Self::commit_rx_frame`]) and cleared by the space
    /// ([`Self::read_dr`]).
    fn dr_error_bits(&self) -> u32 {
        if self.dr_oe { DR_OE } else { 0 }
    }

    /// Write a UART register.
    /// Returns `Some(byte)` if a byte was written to UARTDR (for trace recording).
    pub fn write(&mut self, offset: u32, value: u32) -> Option<u8> {
        let result = match offset {
            0x000 => {
                let byte = value as u8;
                let accepted = self.tx_fifo.len() < self.tx_capacity();
                if accepted {
                    self.tx_fifo.push_back(byte);
                }
                if !self.tx_wire_enabled {
                    self.ris |= INT_TX;
                } else if (self.lcr_h & LCR_H_FEN == 0 && accepted)
                    || self.tx_fifo.len() > self.tx_threshold()
                {
                    self.ris &= !INT_TX;
                }
                Some(byte)
            }
            0x004 => {
                // UARTECR: any write clears the sticky receive error bits.
                self.rsr = 0;
                None
            }
            0x020 => {
                self.ilpr = value & 0xFF;
                None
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
                self.divisor = self.ibrd * 64 + self.fbrd;
                // TODO(pl011 fidelity): the real part flushes both FIFOs on a
                // UARTLCR_H write; queued frames are kept here because every
                // existing RX test injects before configuring LCR_H. Growing
                // the capacity (FEN 0 -> 1) frees space and so ends an overrun.
                if self.rx_fifo.len() < self.rx_capacity() {
                    self.dr_oe = false;
                }
                self.update_rx_irq();
                None
            }
            0x030 => {
                let was_receiving = self.is_enabled() && self.is_rx_enabled();
                let leaving_loopback = self.cr & CR_LBE != 0 && value & CR_LBE == 0;
                self.cr = value;
                if leaving_loopback {
                    self.set_n_cts(false);
                }
                // Turning the receiver off takes the wire idle: bytes that
                // were still in flight never arrive. (The *visible* RX FIFO
                // is deliberately left alone — the PL011 spec only flushes
                // it on a UARTLCR_H write, and firmware may legitimately
                // disable the UART and then drain what was already
                // received.)
                if was_receiving && !(self.is_enabled() && self.is_rx_enabled()) {
                    self.flush_rx_pending();
                }
                // Loopback disconnects the receiver from the pin.
                if value & CR_LBE != 0 && self.rx_line.as_mut().is_some_and(RxLine::abort) {
                    self.refresh_wire_state();
                }
                None
            }
            0x034 => {
                self.ifls = value & 0x3f;
                self.update_rx_irq();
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
            0x048 => {
                self.dmacr = value & 7;
                None
            }
            _ => None,
        };
        self.refresh_wire_state();
        result
    }

    /// Consume completed output only while the timed transmitter can run.
    /// If the wire is inactive, disabled, or unconfigured, also consume the
    /// shift register and FIFO so pre-init host drains retain their behavior.
    pub fn drain_tx(&mut self) -> Vec<u8> {
        let mut bytes = std::mem::take(&mut self.tx_output);
        if self.tx_wire_enabled
            && self.is_enabled()
            && self.is_tx_enabled()
            && self.wire_ticks_ratio(self.rx_frame_bits()).is_some()
        {
            return bytes;
        }
        let bypassed = self.tx_shift.is_some() || !self.tx_fifo.is_empty();
        if let Some((byte, _)) = self.tx_shift.take() {
            bytes.push(byte);
        }
        if self.tx_wire_enabled && bypassed {
            self.host_drain_bypassed_wire = true;
        }
        bytes.extend(self.tx_fifo.drain(..));
        self.refresh_wire_state();
        bytes
    }

    /// Inject a byte into the RX FIFO immediately (test/replay path).
    ///
    /// Deliberately unchanged in semantics and timing: the byte is visible
    /// at UARTDR on the very next read. The baud-paced counterpart is
    /// [`Self::enqueue_rx_paced`].
    ///
    /// If the RX FIFO is full the byte is lost and the overrun condition
    /// (UARTRSR.OE + UARTRIS.OEIS) is raised, as on real hardware.
    pub fn inject_rx(&mut self, byte: u8) {
        // Immediate injections have no virtual arrival tick, so RT stays unarmed.
        self.rt_due = None;
        self.ris &= !INT_RT;
        self.commit_rx_frame(u16::from(byte));
        self.refresh_wire_state();
    }

    /// Move one byte into the RX FIFO, applying overrun semantics.
    /// Returns `false` when the byte was dropped by an overrun.
    fn commit_rx_frame(&mut self, frame: u16) -> bool {
        if self.rx_fifo.len() < self.rx_capacity() {
            self.rx_fifo.push_back(frame);
            self.ris |= (u32::from(frame >> 8) & 7) << 7;
            self.update_rx_irq();
            true
        } else {
            self.missed_rx();
            false
        }
    }

    /// Surface unreported host frame loss through the receiver overrun latch.
    pub fn missed_rx(&mut self) {
        self.rsr |= RSR_OE;
        self.dr_oe = true;
        self.ris |= INT_OE;
    }

    /// Whether any UART interrupt source is unmasked.
    pub fn has_irq_enabled(&self) -> bool {
        self.imsc != 0
    }

    /// Check if there are masked interrupts pending.
    pub fn has_pending_interrupt(&self) -> bool {
        (self.ris & self.imsc) != 0
    }

    /// Pin the paced RX path to a fixed baud, ignoring UARTIBRD/UARTFBRD.
    ///
    /// Intended for fixtures and replay, where the arrival cadence should be
    /// independent of what the firmware happens to program. `None` (the
    /// default) restores register-derived pacing. A `Some(0)` override is
    /// treated as "no override".
    pub fn set_rx_baud_override(&mut self, baud: Option<u32>) {
        self.rx_baud_override = baud.filter(|b| *b > 0);
    }

    /// The currently active paced-RX baud override, if any.
    pub fn rx_baud_override(&self) -> Option<u32> {
        self.rx_baud_override
    }

    /// Preserve bytes already shifted onto the wire and host RX pacing configuration.
    pub fn reset_keep_host_state(&mut self) {
        let output = std::mem::take(&mut self.tx_output);
        let baud = self.rx_baud_override;
        let rx_line = self.rx_line.as_ref();
        let rx_line = rx_line.map(|line| RxLine::new(line.is_high()));
        let tx_wire_enabled = self.tx_wire_enabled;
        let ref_clk_hz = self.ref_clk_hz;
        let sys_clk_hz = self.sys_clk_hz;
        let host_drain_bypassed_wire = self.host_drain_bypassed_wire;
        *self = Self::new();
        self.tx_output = output;
        self.rx_baud_override = baud;
        self.rx_line = rx_line;
        self.tx_wire_enabled = tx_wire_enabled;
        self.ref_clk_hz = ref_clk_hz;
        self.sys_clk_hz = sys_clk_hz;
        self.host_drain_bypassed_wire = host_drain_bypassed_wire;
    }

    /// Number of bits on the wire per RX frame: start + data + parity + stop.
    fn rx_frame_bits(&self) -> u64 {
        let data_bits = 5 + ((self.lcr_h >> LCR_H_WLEN_SHIFT) & 0x3) as u64;
        let parity = u64::from(self.lcr_h & LCR_H_PEN != 0);
        let stop = if self.lcr_h & LCR_H_STP2 != 0 { 2 } else { 1 };
        1 + data_bits + parity + stop
    }

    /// One RX frame's wire time in system ticks, as an exact rational
    /// `numerator / denominator` pair (no rounding applied).
    ///
    /// PL011 bit time is `16 * IBRD + FBRD / 4` reference-clock cycles
    /// (datasheet Table 3-11), so the numerator is scaled by 4 to keep the
    /// Q6 fractional divisor exact. Returns `None` when the baud generator
    /// has not been programmed.
    fn rx_frame_ticks_ratio(&self) -> Option<(u64, u64)> {
        self.rx_bits_ticks_ratio(self.rx_frame_bits())
    }

    fn rx_bits_ticks_ratio(&self, bits: u64) -> Option<(u64, u64)> {
        if let Some(baud) = self.rx_baud_override {
            return Some((bits * self.sys_clk_hz, u64::from(baud)));
        }
        self.wire_ticks_ratio(bits)
    }

    fn wire_ticks_ratio(&self, bits: u64) -> Option<(u64, u64)> {
        let (bit_num, bit_den) = self.programmed_bit_ticks()?;
        Some((bits * bit_num, bit_den))
    }

    /// Programmed TX bit time and framing in system ticks.
    pub fn tx_line_config(&self) -> Option<mimop::board_io::UartLineConfig> {
        self.line_config(false)
    }

    /// RX framing with the host's optional baud override.
    pub fn rx_line_config(&self) -> Option<mimop::board_io::UartLineConfig> {
        self.line_config(true)
    }

    fn line_config(&self, rx: bool) -> Option<mimop::board_io::UartLineConfig> {
        use mimop::board_io::{UartLineConfig, UartParity};
        let (bit_ticks_num, bit_ticks_den) = if rx {
            if let Some(baud) = self.rx_baud_override {
                (self.sys_clk_hz, u64::from(baud))
            } else {
                self.programmed_bit_ticks()?
            }
        } else {
            self.programmed_bit_ticks()?
        };
        Some(UartLineConfig {
            bit_ticks_num,
            bit_ticks_den,
            data_bits: 5 + ((self.lcr_h >> LCR_H_WLEN_SHIFT) & 3) as u8,
            parity: if self.lcr_h & LCR_H_PEN == 0 {
                UartParity::None
            } else if self.lcr_h & (1 << 2) != 0 {
                UartParity::Even
            } else {
                UartParity::Odd
            },
            stop_bits: if self.lcr_h & LCR_H_STP2 != 0 { 2 } else { 1 },
        })
    }

    fn programmed_bit_ticks(&self) -> Option<(u64, u64)> {
        if self.divisor == 0 {
            return None;
        }
        Some((
            u64::from(self.divisor) * self.sys_clk_hz,
            4 * self.ref_clk_hz,
        ))
    }

    /// PL011 TXD for an observer sampling inside a frame. Work backwards
    /// from the scheduled completion including the fractional tick carry.
    pub fn tx_pad(&self, now: u64) -> bool {
        if self.lcr_h & 1 != 0 {
            return false;
        }
        let (Some((byte, due)), Some((num, den))) = (self.tx_shift, self.programmed_bit_ticks())
        else {
            return true;
        };
        let remaining = u128::from(due.saturating_sub(now)) * u128::from(den)
            + u128::from(self.tx_frame_phase_acc);
        let bit = self.rx_frame_bits().saturating_sub(
            remaining
                .saturating_sub(u128::from(den) - 1)
                .div_ceil(u128::from(num)) as u64,
        );
        let width = 5 + ((self.lcr_h >> LCR_H_WLEN_SHIFT) & 3);
        if bit == 0 {
            false
        } else if bit <= u64::from(width) {
            byte & (1 << (bit - 1)) != 0
        } else if bit == u64::from(width) + 1 && self.lcr_h & LCR_H_PEN != 0 {
            self.parity_bit(u32::from(byte) & (0xff >> (8 - width)))
        } else {
            true
        }
    }

    /// When the next bit of the current character starts on TXD, as [`Self::tx_pad`] shows it.
    pub fn next_tx_bit(&self, now: u64) -> Option<u64> {
        let (Some((_, due)), Some((num, den))) = (self.tx_shift, self.programmed_bit_ticks())
        else {
            return None;
        };
        let (num, den) = (u128::from(num), u128::from(den));
        let carry = den - 1;
        // Bits that are left, in the unit of `num`, as `tx_pad` rounds them.
        let left = |rest: u128| rest.saturating_sub(carry).div_ceil(num);
        let phase = u128::from(self.tx_frame_phase_acc);
        let rest = u128::from(due.saturating_sub(now)) * den + phase;
        let fewer = left(rest).checked_sub(1)? * num + carry;
        let before = fewer.saturating_sub(phase) / den;
        Some(due.saturating_sub(before.try_into().unwrap_or(u64::MAX)))
    }

    /// When the frame on TX ends, if there is one.
    #[inline]
    pub fn tx_frame_end(&self) -> Option<u64> {
        self.tx_shift.map(|(_, due)| due)
    }

    /// Earliest TX transition; an idle transmitter with queued data starts at `now`.
    pub fn next_tx_due(&self, now: u64) -> Option<u64> {
        if !self.tx_wire_enabled {
            return None;
        }
        if let Some((_, due)) = self.tx_shift {
            return Some(due.max(now));
        }
        if self.is_enabled()
            && self.is_tx_enabled()
            && self.can_send()
            && !self.tx_fifo.is_empty()
            && self.wire_ticks_ratio(self.rx_frame_bits()).is_some()
        {
            Some(now)
        } else {
            None
        }
    }

    /// Complete frames and load the shift register at their virtual ticks.
    pub fn commit_due_tx(&mut self, now: u64) {
        if !self.tx_wire_enabled {
            return;
        }
        if let Some((byte, due)) = self.tx_shift {
            if due > now {
                return;
            }
            self.tx_shift = None;
            if self.cr & CR_LBE != 0 {
                self.receive_wire(byte, now);
            } else {
                self.tx_output.push(byte);
            }
        }
        if self.tx_shift.is_none()
            && self.is_enabled()
            && self.is_tx_enabled()
            && self.can_send()
            && let Some((numer, denom)) = self.wire_ticks_ratio(self.rx_frame_bits())
            && let Some(byte) = self.tx_fifo.pop_front()
        {
            let old_level = self.tx_fifo.len() + 1;
            if (self.lcr_h & LCR_H_FEN == 0 || old_level > self.tx_threshold())
                && self.tx_fifo.len() <= self.tx_threshold()
            {
                self.ris |= INT_TX;
            }
            let scaled = numer + self.tx_frame_phase_acc;
            self.tx_frame_phase_acc = scaled % denom;
            self.tx_shift = Some((byte, now.saturating_add((scaled / denom).max(1))));
        }
        self.refresh_wire_state();
    }

    pub fn next_rt_due(&self, now: u64) -> Option<u64> {
        self.rt_due.map(|due| due.max(now))
    }

    pub fn commit_due_rt(&mut self, now: u64) {
        if self.rt_due.is_some_and(|due| due <= now) {
            self.rt_due = None;
            if !self.rx_fifo.is_empty() {
                self.ris |= INT_RT;
            }
        }
        self.refresh_wire_state();
    }

    /// One RX frame's wire time in system ticks, rounded down, ignoring the
    /// sub-tick phase accumulator. Read-only companion of the enqueue path,
    /// useful for tests and diagnostics. `None` = baud not configured.
    pub fn rx_frame_ticks(&self) -> Option<u64> {
        self.rx_frame_ticks_ratio()
            .map(|(numer, denom)| (numer / denom).max(1))
    }

    /// Consume one frame time, folding the division remainder into the phase
    /// accumulator so a long burst has zero cumulative drift.
    fn take_rx_frame_ticks(&mut self) -> Option<u64> {
        let (numer, denom) = self.rx_frame_ticks_ratio()?;
        let numer = numer + self.rx_frame_phase_acc;
        self.rx_frame_phase_acc = numer % denom;
        // Floor at one tick: a degenerate configuration must still advance
        // time, otherwise a whole burst would land on a single tick.
        Some((numer / denom).max(1))
    }

    /// Queue a byte on the virtual RX wire, to arrive one frame time after
    /// the byte ahead of it (or after `now` when the wire is idle).
    ///
    /// The frame time is computed — and frozen — here, from the baud
    /// divisors in force at this instant. Firmware that reprograms
    /// UARTIBRD/UARTFBRD afterwards does not retime bytes already on the
    /// wire, which is both physically correct and a determinism requirement.
    ///
    /// `now` is the current virtual tick (system-clock units).
    pub fn enqueue_rx_paced(&mut self, byte: u8, now: u64) -> RxEnqueue {
        self.enqueue_rx_frame_paced(u16::from(byte), now)
    }

    pub fn enqueue_rx_paced_error(
        &mut self,
        byte: u8,
        error: mimop::fault::UartLineError,
        now: u64,
    ) -> RxEnqueue {
        use mimop::fault::UartLineError;
        // PL011 TRM UARTDR: a break enters one zero character with BE and FE.
        let frame = match error {
            UartLineError::Framing => u16::from(byte) | (1 << 8),
            // PL011 TRM UARTLCR_H.PEN: no parity bit is checked when PEN is clear.
            // Freeze this decision with the frame at enqueue time.
            UartLineError::Parity => {
                u16::from(byte) | (u16::from(self.lcr_h & LCR_H_PEN != 0) << 9)
            }
            UartLineError::Break => (1 << 8) | (1 << 10),
            UartLineError::Noise => return RxEnqueue::ReceiverDisabled,
        };
        self.enqueue_rx_frame_paced(frame, now)
    }

    fn enqueue_rx_frame_paced(&mut self, frame: u16, now: u64) -> RxEnqueue {
        if !self.is_enabled() || !self.is_rx_enabled() {
            return RxEnqueue::ReceiverDisabled;
        }
        if self.cr & (1 << 14) != 0
            && self.rx_pending.len() + self.rx_fifo.len() >= self.rx_threshold()
        {
            return RxEnqueue::QueueFull {
                retry_tick: self
                    .rx_pending
                    .front()
                    .map_or_else(
                        || now.saturating_add(self.rx_frame_ticks().unwrap_or(1)),
                        |p| p.due,
                    )
                    .max(now.saturating_add(1)),
            };
        }
        if self.rx_pending.len() >= RX_PENDING_CAP {
            let retry_tick = self.next_rx_due(now.saturating_add(1)).unwrap();
            return RxEnqueue::QueueFull { retry_tick };
        }
        if self.rx_pending.is_empty() {
            // Wire was idle: start the next frame on a clean phase so a
            // lone byte always has the same, reproducible arrival offset.
            self.rx_frame_phase_acc = 0;
        }
        let Some(frame_ticks) = self.take_rx_frame_ticks() else {
            return RxEnqueue::BaudUnconfigured;
        };
        // Schedule relative to the last byte already queued (queue-based, so
        // byte N of a bulk push lands at enqueue_tick + N * frame_ticks with
        // no floating baseline). `max(now)` guards the pathological case of
        // an overdue queue that has not been committed yet.
        let base = self.rx_pending.back().map_or(now, |p| p.due.max(now));
        let due = base.saturating_add(frame_ticks);
        self.rx_pending.push_back(PendingRx { frame, due });
        self.refresh_wire_state();
        RxEnqueue::Accepted { due }
    }

    /// Whether any byte is in flight on the RX wire. Cheap fast-path guard
    /// for the per-tick dispatch in the SoC's `step_one`.
    #[inline]
    pub fn has_pending_rx(&self) -> bool {
        !self.rx_pending.is_empty()
    }

    /// Number of bytes currently in flight on the RX wire.
    pub fn pending_rx_len(&self) -> usize {
        self.rx_pending.len()
    }

    /// Tick at which the next in-flight byte lands in the RX FIFO.
    ///
    /// Pure function of the queue head (never a scan), so the accessor keeps
    /// the shape a global scheduler — or the future batch-execution
    /// break-point search — would need. Already-overdue heads clamp to `now`
    /// so a caller comparing `== Some(now)` never loses a byte.
    #[inline]
    pub fn next_rx_due(&self, now: u64) -> Option<u64> {
        self.rx_pending.front().map(|p| p.due.max(now))
    }

    /// Commit every in-flight byte whose arrival tick has been reached.
    /// Returns how many bytes moved into the RX FIFO (dropped overruns are
    /// not counted, but their OE side effect is applied).
    pub fn commit_due_rx(&mut self, now: u64) -> usize {
        let mut committed = 0;
        while let Some(front) = self.rx_pending.front() {
            if front.due > now {
                break;
            }
            let frame = self
                .rx_pending
                .pop_front()
                .expect("front() just matched")
                .frame;
            committed += usize::from(self.arrive(frame, now));
        }
        committed += usize::from(self.finish_line_frame(now));
        self.refresh_wire_state();
        committed
    }

    /// Receive a frame at the end of its time on the wire.
    fn arrive(&mut self, frame: u16, now: u64) -> bool {
        let received = self.commit_rx_frame(frame);
        if received && let Some((numer, denom)) = self.rx_bits_ticks_ratio(32) {
            self.rt_due = Some(now.saturating_add((numer / denom).max(1)));
            self.ris &= !INT_RT;
        }
        received
    }

    /// Whether an outside signal has reached RXD.
    pub fn has_rx_line(&self) -> bool {
        self.rx_line.is_some()
    }

    /// The level of RXD while something outside the chip drives it.
    pub fn set_rx_line(&mut self, high: bool, now: u64) {
        if self
            .rx_line
            .as_ref()
            .is_some_and(|line| line.is_high() == high)
        {
            return;
        }
        self.finish_line_frame(now);
        let timing = self.rx_timing();
        self.rx_line
            .get_or_insert_with(|| RxLine::new(true))
            .set(high, now, timing);
        self.refresh_wire_state();
    }

    /// What the receiver expects on RXD, or `None` while it does not look at the pin.
    fn rx_timing(&self) -> Option<FrameTiming> {
        let receiving = self.is_enabled() && self.is_rx_enabled() && self.cr & CR_LBE == 0;
        let bit_ticks = self.programmed_bit_ticks().filter(|_| receiving)?;
        Some(FrameTiming {
            bit_ticks,
            bits: (self.data_bits() + u32::from(self.lcr_h & LCR_H_PEN != 0)) as u8,
        })
    }

    /// Until when no change of RXD from `known` on can show anywhere in the block. A frame does
    /// so when its stop bit is sampled.
    pub fn rx_line_free_until(&self, known: u64) -> u64 {
        match (&self.rx_line, self.rx_timing()) {
            (Some(line), Some(timing)) => line.earliest_due(known, timing),
            (None, Some(timing)) => RxLine::new(true).earliest_due(known, timing),
            (_, None) => u64::MAX,
        }
    }

    fn data_bits(&self) -> u32 {
        5 + ((self.lcr_h >> LCR_H_WLEN_SHIFT) & 3)
    }

    /// Receive the frame on RXD once its stop bit has been sampled.
    fn finish_line_frame(&mut self, now: u64) -> bool {
        let Some(frame) = self.rx_line.as_mut().and_then(|line| line.take(now)) else {
            return false;
        };
        let width = self.data_bits();
        let data = frame.bits & (0xff >> (8 - width));
        let mut word = data;
        if frame.is_break() {
            // One zero character, without a parity error.
            word = (1 << 8) | (1 << 10);
        } else {
            word |= u16::from(!frame.stop) << 8;
            if self.lcr_h & LCR_H_PEN != 0 {
                let parity = frame.bits >> width & 1 != 0;
                word |= u16::from(parity != self.parity_bit(data.into())) << 9;
            }
        }
        self.arrive(word, now)
    }

    /// The parity bit that belongs to a character (RP2040 §4.2.8, UARTLCR_H).
    fn parity_bit(&self, data: u32) -> bool {
        let odd = self.lcr_h & 4 == 0;
        odd ^ (self.lcr_h & 0x80 == 0 && !data.count_ones().is_multiple_of(2))
    }

    /// Drop every byte still in flight and reset the pacing phase.
    pub fn flush_rx_pending(&mut self) {
        self.rx_pending.clear();
        self.rx_frame_phase_acc = 0;
        if let Some(line) = &mut self.rx_line {
            line.abort();
        }
        self.refresh_wire_state();
    }
}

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

impl mimop::state::RestoreState for Uart {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState("Uart state".into()))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_disabled_rx_is_one_deep_holding_register() {
        let mut uart = Uart::new();
        uart.inject_rx(42);
        assert_eq!(uart.read(0x018) & (FR_RXFF | FR_RXFE), FR_RXFF);
        uart.inject_rx(43);
        assert_eq!(uart.read(0x004) & RSR_OE, RSR_OE);
        assert_eq!(uart.read_dr(), DR_OE | 42);
        assert_eq!(uart.read(0x018) & (FR_RXFF | FR_RXFE), FR_RXFE);
    }

    #[test]
    fn enabling_fifo_frees_space_after_holding_register_overrun() {
        let mut uart = Uart::new();
        uart.inject_rx(1);
        uart.inject_rx(2);
        uart.write(0x02C, LCR_H_FEN);
        assert_eq!(uart.read_dr(), 1);
        assert_eq!(uart.read(0x004) & RSR_OE, RSR_OE);
    }

    #[test]
    fn clearing_fen_keeps_queued_frames_and_overruns_new_ones() {
        let mut uart = Uart::new();
        uart.write(0x02C, LCR_H_FEN);
        for i in 0..32 {
            assert_eq!(uart.read(0x018) & FR_RXFF, 0);
            uart.inject_rx(i);
        }
        assert_ne!(uart.read(0x018) & FR_RXFF, 0);
        uart.write(0x02C, 0);
        assert!(uart.valid_saved_state());
        assert_eq!(uart.read_dr(), 0);
        uart.inject_rx(99);
        assert_ne!(uart.read(0x004) & RSR_OE, 0);
        for i in 1..32 {
            assert_eq!(uart.read_dr() & 0xff, i);
        }
        assert!(!uart.rx_available());
    }

    #[test]
    fn paced_line_errors_are_per_character_and_interrupts_are_sticky() {
        let mut uart = uart_115200();
        uart.write(0x030, 0x301);
        uart.write(0x02c, LCR_H_PEN);
        uart.write(0x038, (1 << 7) | (1 << 8) | (1 << 9));
        for (byte, error, bit) in [
            (b'F', mimop::fault::UartLineError::Framing, 1 << 8),
            (b'P', mimop::fault::UartLineError::Parity, 1 << 9),
            (0, mimop::fault::UartLineError::Break, (1 << 8) | (1 << 10)),
        ] {
            let RxEnqueue::Accepted { due } = uart.enqueue_rx_paced_error(byte, error, 0) else {
                panic!()
            };
            uart.commit_due_rx(due);
            assert_eq!(uart.read(0x03c) & (bit >> 1), bit >> 1);
            assert_eq!(uart.read(0x040) & (bit >> 1), bit >> 1);
            assert!(uart.has_pending_interrupt());
            assert_eq!(uart.read_dr() & (0xff | bit), u32::from(byte) | bit);
            assert_ne!(uart.read(0x004) & (bit >> 8), 0);
            uart.write(0x004, 0);
            assert_eq!(uart.read(0x004), 0);
        }
        assert_ne!(uart.read(0x03c) & ((1 << 7) | (1 << 8) | (1 << 9)), 0);
        uart.write(0x044, (1 << 7) | (1 << 8) | (1 << 9));
        assert_eq!(uart.read(0x040) & ((1 << 7) | (1 << 8) | (1 << 9)), 0);
    }

    #[test]
    fn parity_disabled_at_enqueue_delivers_data_without_error() {
        let mut uart = uart_115200();
        uart.write(0x030, 0x301);
        let RxEnqueue::Accepted { due } =
            uart.enqueue_rx_paced_error(b'P', mimop::fault::UartLineError::Parity, 0)
        else {
            panic!()
        };
        uart.write(0x02c, LCR_H_PEN);
        uart.commit_due_rx(due);
        assert_eq!(uart.read_dr(), u32::from(b'P'));
    }

    #[test]
    fn cached_wire_deadline_tracks_rx_tx_and_timeout() {
        let mut uart = uart_115200();
        assert_eq!(uart.next_wire_due(), u64::MAX);
        uart.write(0x030, 0x301);
        uart.write(0, b'T'.into());
        assert_eq!(uart.next_wire_due(), 0);
        uart.commit_due_tx(0);
        assert_eq!(uart.next_wire_due(), FRAME_TICKS_115200);

        let RxEnqueue::Accepted { due } = uart.enqueue_rx_paced(b'R', 0) else {
            panic!()
        };
        assert_eq!(uart.next_wire_due(), due.min(FRAME_TICKS_115200));
        uart.commit_due_rx(due);
        let timeout = uart.next_rt_due(due).unwrap();
        assert_eq!(uart.next_wire_due(), timeout.min(FRAME_TICKS_115200));
        uart.commit_due_tx(FRAME_TICKS_115200);
        assert_eq!(uart.next_wire_due(), timeout);
        uart.read_dr();
        assert_eq!(uart.next_wire_due(), u64::MAX);
    }

    /// Runs a transmitter and a receiver that see each other only through the line.
    fn over_the_line(lcr_h: [u32; 2], divisor: [u32; 2], bytes: &[u8]) -> Vec<u32> {
        let [mut tx, mut rx] = [0, 1].map(|i| {
            let mut uart = Uart::new();
            uart.write(0x024, divisor[i] / 64);
            uart.write(0x028, divisor[i] % 64);
            uart.write(0x02c, lcr_h[i] | LCR_H_FEN);
            uart.write(0x030, 0x301);
            uart
        });
        for &byte in bytes {
            tx.write(0, byte.into());
        }
        rx.set_rx_line(true, 0);
        let mut words = vec![];
        for now in 1..(bytes.len() as u64 + 2) * 2 * FRAME_TICKS_115200 {
            if tx.next_wire_due() <= now {
                tx.commit_due_tx(now);
            }
            rx.set_rx_line(tx.tx_pad(now), now);
            if rx.next_wire_due() <= now {
                rx.commit_due_rx(now);
            }
            while rx.rx_available() {
                words.push(rx.read_dr());
            }
        }
        words
    }

    #[test]
    fn a_receiver_decodes_the_line() {
        let bytes = [0x00, 0x55, 0xa7, 0xff, 0x80];
        for lcr_h in 0..128 {
            // Word length, stick parity, even parity, parity enable and two stop bits.
            let lcr_h =
                (lcr_h & 3) << 5 | (lcr_h & 4) << 5 | (lcr_h & 0x18) >> 2 | (lcr_h & 0x20) >> 2;
            let mask = 0xff >> (3 - (lcr_h >> 5 & 3));
            let expected: Vec<u32> = bytes.iter().map(|&b| u32::from(b) & mask).collect();
            let words = over_the_line([lcr_h; 2], [26 * 64 + 3; 2], &bytes);
            assert_eq!(words, expected, "{lcr_h:#x}");
        }
        // 3 % apart, the last sample is still inside its bit.
        for divisor in [1617, 1717] {
            let words = over_the_line([0x60; 2], [1667, divisor], &bytes);
            assert_eq!(words, bytes.map(u32::from), "{divisor}");
        }
    }

    #[test]
    fn a_receiver_reports_line_errors() {
        // Even against odd parity.
        let words = over_the_line([0x66, 0x62], [1667; 2], &[0x31, 0]);
        assert_eq!(words, [0x231, 0x200]);
        // Twice the baud rate reads each bit twice.
        let words = over_the_line([0x60; 2], [1667, 833], &[0x55]);
        assert_eq!(words[0], 0x166);

        let bit = FRAME_TICKS_115200 / 10;
        let mut uart = uart_115200();
        uart.set_rx_line(false, 10);
        assert_ne!(uart.next_wire_due(), u64::MAX, "the line idles high");
        let mut uart = uart_115200();
        uart.set_rx_line(true, 0);
        uart.set_rx_line(false, 10);
        uart.set_rx_line(true, 10 + bit / 3);
        assert_eq!(uart.next_wire_due(), u64::MAX, "too short for a start bit");
        // A break is one character, however long it lasts.
        uart.set_rx_line(false, 10 * bit);
        uart.commit_due_rx(20 * bit);
        assert_eq!(uart.read_dr(), 0x500);
        uart.commit_due_rx(50 * bit);
        uart.set_rx_line(true, 50 * bit);
        assert!(!uart.rx_available());
        // Loopback cuts off the frame that is arriving.
        uart.set_rx_line(false, 52 * bit);
        let cr = uart.read(0x030);
        uart.write(0x030, cr | CR_LBE);
        assert_eq!(uart.next_wire_due(), u64::MAX);
        uart.write(0x030, cr);
        uart.set_rx_line(true, 58 * bit);
        // The receiver misses a frame that it is not enabled for.
        uart.write(0x030, 0);
        uart.set_rx_line(false, 60 * bit);
        uart.write(0x030, 0x301);
        uart.set_rx_line(true, 61 * bit);
        assert_eq!(uart.next_wire_due(), u64::MAX);
    }

    #[test]
    fn the_next_bit_is_the_next_change_of_the_line() {
        for divisor in [26 * 64 + 3, 67 * 64 + 52, 64] {
            let mut uart = Uart::new();
            uart.write(0x24, divisor >> 6);
            uart.write(0x28, divisor & 63);
            uart.write(0x2c, 0x60);
            uart.write(0x30, 0x301);
            // It differs from the start bit, and each bit from the one before.
            uart.write(0, 0x55);
            uart.commit_due_tx(0);
            let mut now = 0;
            for _ in 0..9 {
                let next = uart.next_tx_bit(now).unwrap();
                assert!(next > now);
                assert_eq!(uart.tx_pad(next - 1), uart.tx_pad(now));
                assert_ne!(uart.tx_pad(next), uart.tx_pad(now), "{divisor} {next}");
                now = next;
            }
        }
    }

    #[test]
    fn tx_pad_samples_start_data_stop() {
        let mut uart = uart_115200();
        uart.write(0x02c, 3 << 5);
        uart.write(0x030, 0x301);
        assert!(uart.tx_pad(0));
        uart.write(0, 1);
        uart.commit_due_tx(0);
        assert!(!uart.tx_pad(0));
        assert!(uart.tx_pad(FRAME_TICKS_115200 * 15 / 100));
        assert!(!uart.tx_pad(FRAME_TICKS_115200 / 4));
        assert!(uart.tx_pad(FRAME_TICKS_115200 - 1));
    }

    #[test]
    fn tx_wire_and_transition_irq() {
        let mut uart = uart_115200();
        uart.write(0x02c, (3 << 5) | (1 << 4));
        uart.write(0x030, 0x301);
        uart.write(0x034, 0); // TX threshold: 1/8 FIFO
        uart.write(0x038, INT_TX);
        assert_eq!(uart.read(0x03c) & INT_TX, 0);
        for b in 0..6 {
            uart.write(0, b);
        }
        assert_eq!(uart.read(0x018) & FR_TXFE, 0);
        assert_eq!(uart.read(0x018) & FR_BUSY, FR_BUSY); // BUSY
        uart.commit_due_tx(0);
        assert_eq!(uart.next_tx_due(0), Some(FRAME_TICKS_115200));
        assert_eq!(uart.read(0x03c) & INT_TX, 0);
        uart.commit_due_tx(FRAME_TICKS_115200);
        assert_eq!(uart.read(0x03c) & INT_TX, INT_TX);
        uart.write(0, 6);
        assert_eq!(uart.read(0x03c) & INT_TX, 0);
        for _ in 1..7 {
            let due = uart.next_tx_due(0).unwrap();
            uart.commit_due_tx(due);
        }
        assert_eq!(uart.drain_tx(), (0..7).collect::<Vec<_>>());
        assert_eq!(uart.read(0x018) & FR_BUSY, 0);
    }

    #[test]
    fn rx_ifls_timeout_and_dma_registers() {
        let mut uart = uart_115200();
        uart.write(0x02c, (3 << 5) | (1 << 4));
        uart.write(0x034, 4 << 3); // RX threshold: 7/8
        uart.write(0x048, 7);
        assert_eq!(uart.read(0x034), 4 << 3);
        assert_eq!(uart.read(0x048), 7);
        for b in 0..27 {
            uart.inject_rx(b);
        }
        assert_eq!(uart.read(0x03c) & INT_RX, 0);
        uart.inject_rx(27);
        assert_eq!(uart.read(0x03c) & INT_RX, INT_RX);
        uart.read_dr();
        assert_eq!(uart.read(0x03c) & INT_RX, 0);
        while uart.read(0x018) & FR_RXFE == 0 {
            uart.read_dr();
        }
        assert_eq!(uart.next_rt_due(0), None); // immediate injection has no tick
        let RxEnqueue::Accepted { due } = uart.enqueue_rx_paced(1, 0) else {
            panic!()
        };
        uart.commit_due_rx(due);
        let rt_due = uart.next_rt_due(due).unwrap();
        assert_eq!(
            rt_due - due,
            32 * 1667 * 125_000_000 / (4 * UART_REF_CLK_HZ)
        );
        uart.commit_due_rt(rt_due - 1);
        assert_eq!(uart.read(0x03c) & (1 << 6), 0);
        uart.commit_due_rt(rt_due);
        assert_ne!(uart.read(0x03c) & (1 << 6), 0);
        uart.write(0x044, 1 << 6);
        assert_eq!(uart.read(0x03c) & (1 << 6), 0);
    }

    #[test]
    fn timeout_restarts_on_next_paced_character_and_clears_on_empty() {
        let mut uart = uart_115200();
        uart.write(0x02C, uart.lcr_h | LCR_H_FEN);
        let RxEnqueue::Accepted { due: first } = uart.enqueue_rx_paced(1, 0) else {
            panic!()
        };
        uart.commit_due_rx(first);
        let original_timeout = uart.next_rt_due(first).unwrap();
        let RxEnqueue::Accepted { due: second } = uart.enqueue_rx_paced(2, first) else {
            panic!()
        };
        uart.commit_due_rx(second);
        assert!(uart.next_rt_due(second).unwrap() > original_timeout);
        uart.commit_due_rt(original_timeout);
        assert_eq!(uart.read(0x03c) & INT_RT, 0);
        uart.commit_due_rt(u64::MAX);
        assert_ne!(uart.read(0x03c) & INT_RT, 0);
        uart.read_dr();
        uart.read_dr();
        assert_eq!(uart.read(0x03c) & INT_RT, 0);
    }

    #[test]
    fn timeout_uses_paced_receive_baud_override() {
        let mut uart = Uart::new();
        uart.write(0x030, 0x201);
        uart.set_rx_baud_override(Some(1_000_000));
        let RxEnqueue::Accepted { due } = uart.enqueue_rx_paced(1, 0) else {
            panic!()
        };
        uart.commit_due_rx(due);
        assert_eq!(uart.next_rt_due(due), Some(due + 32 * 125));
    }

    #[test]
    fn drain_preserves_completed_shift_and_fifo_order() {
        let mut uart = uart_115200();
        uart.write(0x02c, (3 << 5) | LCR_H_FEN);
        uart.write(0x030, 0x101);
        for byte in b"ABC" {
            uart.write(0, u32::from(*byte));
        }
        uart.commit_due_tx(0);
        uart.commit_due_tx(FRAME_TICKS_115200);
        assert_eq!(uart.drain_tx(), b"A");
        assert_ne!(uart.read(0x018) & FR_BUSY, 0);
        for _ in 0..2 {
            let due = uart.next_tx_due(0).unwrap();
            uart.commit_due_tx(due);
        }
        assert_eq!(uart.drain_tx(), b"BC");
        assert_eq!(uart.next_tx_due(3 * FRAME_TICKS_115200), None);
    }

    #[test]
    fn drain_mid_frame_does_not_advance_tx_wire() {
        let mut uart = uart_115200();
        uart.write(0x02c, (3 << 5) | LCR_H_FEN);
        uart.write(0x030, 0x101);
        uart.write(0, b'A'.into());
        uart.write(0, b'B'.into());
        uart.commit_due_tx(0);
        let first_due = uart.next_tx_due(1).unwrap();
        assert!(uart.drain_tx().is_empty());
        assert_ne!(uart.read(0x018) & FR_BUSY, 0);
        assert_eq!(uart.next_tx_due(1), Some(first_due));
        uart.commit_due_tx(first_due - 1);
        assert!(uart.drain_tx().is_empty());
        uart.commit_due_tx(first_due);
        assert_eq!(uart.drain_tx(), b"A");
        let second_due = uart.next_tx_due(first_due).unwrap();
        assert_eq!(second_due, 2 * first_due + 1);
        uart.commit_due_tx(second_due - 1);
        assert!(uart.drain_tx().is_empty());
        uart.commit_due_tx(second_due);
        assert_eq!(uart.drain_tx(), b"B");
        assert_eq!(uart.read(0x018) & FR_BUSY, 0);
    }

    #[test]
    fn clock_specific_constructor_keeps_tx_wire_inactive_until_soc_opts_in() {
        let mut uart = Uart::with_sys_clk_hz(150_000_000);
        uart.write(0x024, 26);
        uart.write(0x030, 0x101);
        uart.write(0, b'A'.into());
        uart.write(0, b'B'.into());
        assert_eq!(uart.next_tx_due(0), None);
        uart.commit_due_tx(100_000);
        assert_eq!(uart.drain_tx(), b"AB");
    }

    #[test]
    fn unconfigured_uart_keeps_legacy_host_drain_order() {
        let mut uart = Uart::new();
        uart.write(0, b'A'.into());
        uart.write(0, b'B'.into());
        assert_eq!(uart.next_tx_due(0), None);
        assert_eq!(uart.drain_tx(), b"AB");
    }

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
        uart.write(0x030, 1 | (1 << 8));
        assert!(uart.is_enabled());
        assert!(uart.is_tx_enabled());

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
        let mut uart = uart_115200();
        uart.write(0x030, 1 | (1 << 8));
        uart.write(0x038, INT_TX); // enable TX interrupt
        uart.write(0x000, b'A' as u32);
        assert!(!uart.has_pending_interrupt());
        uart.commit_due_tx(0);
        assert!(uart.has_pending_interrupt());
        assert_eq!(uart.read(0x040), INT_TX); // MIS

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

    #[test]
    fn mmio_trait_read_write() {
        let mut uart = Uart::new();
        uart.write_reg(0x030, 1 | (1 << 8)); // enable
        uart.write_reg(0x000, b'H' as u32); // write via trait
        assert_eq!(uart.read_reg(0x018) & FR_TXFE, 0); // not empty
    }

    #[test]
    fn interrupt_source_trait() {
        let mut uart = uart_115200();
        uart.write(0x030, 0x301);
        assert_eq!(uart.pending_irq_bits(), 0);
        uart.write(0x038, INT_TX | INT_RX); // mask both
        uart.write(0x000, b'A' as u32);
        uart.commit_due_tx(0); // holding register empties
        assert_eq!(uart.pending_irq_bits(), INT_TX);
        uart.inject_rx(b'B'); // triggers RX
        assert_eq!(uart.pending_irq_bits(), INT_TX | INT_RX);
    }

    /// One 8N1 frame at ~115200 baud, in RP2040 ticks (125 MHz).
    const FRAME_TICKS_115200: u64 = 10852;

    #[test]
    fn gated_host_frames() {
        let mut uart = uart_115200();
        let RxEnqueue::Accepted { due } = uart.enqueue_rx_paced(1, 0) else {
            panic!()
        };
        uart.defer(0, due + 1);
        assert!(!uart.has_pending_rx());
        assert_ne!(uart.rsr & RSR_OE, 0);
    }

    /// Enable UART + RX and program 115200 baud on a 48 MHz clk_peri
    /// (IBRD=26, FBRD=3 — the divisors the RP2040 SDK computes).
    fn uart_115200() -> Uart {
        let mut uart = Uart::new();
        uart.write(0x024, 26); // IBRD
        uart.write(0x028, 3); // FBRD
        uart.write(0x02C, 0b11 << 5); // LCR_H: 8 data bits, 1 stop, no parity
        uart.write(0x030, 1 | (1 << 9)); // UARTEN | RXE
        uart
    }

    #[test]
    fn frame_ticks_matches_115200_baud_on_rp2040() {
        let uart = uart_115200();
        // Divisor-exact: 10 bits * (64*26+3)/4 ref cycles * 125e6 / 48e6
        // = 10852 ticks = 86.8 µs — one frame at ~115200 baud.
        assert_eq!(uart.rx_frame_ticks(), Some(FRAME_TICKS_115200));
    }

    #[test]
    fn line_config_preserves_exact_bit_time_and_frame_format() {
        let mut uart = Uart::new();
        assert_eq!(uart.tx_line_config(), None);
        uart.write(0x024, 26);
        uart.write(0x028, 3);
        uart.write(0x02c, (3 << 5) | (1 << 1) | (1 << 2) | (1 << 3));
        let config = uart.tx_line_config().unwrap();
        assert_eq!(
            (config.bit_ticks_num, config.bit_ticks_den),
            ((64 * 26 + 3) * 125_000_000, 4 * UART_REF_CLK_HZ)
        );
        assert_eq!(
            (config.data_bits, config.parity, config.stop_bits),
            (8, mimop::board_io::UartParity::Even, 2)
        );
        assert_eq!(
            config.bit_ticks_num * 12 / config.bit_ticks_den,
            uart.rx_frame_ticks().unwrap()
        );
        uart.set_rx_baud_override(Some(9600));
        assert_eq!(uart.rx_line_config().unwrap().bit_ticks_den, 9600);
        assert_eq!(
            uart.tx_line_config().unwrap().bit_ticks_den,
            4 * UART_REF_CLK_HZ
        );
    }

    #[test]
    fn frame_ticks_scales_with_sys_clk() {
        let mut uart = Uart::with_sys_clk_hz(150_000_000);
        uart.write(0x024, 26);
        uart.write(0x028, 3);
        uart.write(0x02C, 0b11 << 5);
        uart.write(0x030, 1 | (1 << 9));
        // Same wire time, expressed in the faster clock's ticks.
        assert_eq!(uart.rx_frame_ticks(), Some(13023));
        assert_eq!(
            uart.rx_frame_ticks(),
            Some(10 * 1667 * 150_000_000 / (4 * UART_REF_CLK_HZ))
        );
    }

    #[test]
    fn frame_ticks_counts_parity_and_two_stop_bits() {
        let mut uart = uart_115200();
        assert_eq!(uart.rx_frame_ticks(), Some(FRAME_TICKS_115200));
        // PEN + STP2 → 12 bits on the wire instead of 10.
        uart.write(0x02C, (0b11 << 5) | LCR_H_PEN | LCR_H_STP2);
        assert_eq!(
            uart.rx_frame_ticks(),
            Some(12 * 1667 * 125_000_000 / (4 * UART_REF_CLK_HZ))
        );
    }

    #[test]
    fn paced_rx_is_not_visible_before_its_due_tick() {
        let mut uart = uart_115200();
        let RxEnqueue::Accepted { due } = uart.enqueue_rx_paced(b'A', 0) else {
            panic!("expected acceptance");
        };
        assert_eq!(due, FRAME_TICKS_115200);
        assert_eq!(uart.next_rx_due(0), Some(FRAME_TICKS_115200));

        uart.commit_due_rx(due - 1);
        assert!(
            uart.read(0x018) & FR_RXFE != 0,
            "RX FIFO must still be empty"
        );
        uart.commit_due_rx(due);
        assert!(uart.read(0x018) & FR_RXFE == 0);
        assert_eq!(uart.read_dr() & 0xFF, b'A' as u32);
        assert!(!uart.has_pending_rx());
    }

    #[test]
    fn bulk_push_is_spread_one_frame_apart() {
        let mut uart = uart_115200();
        uart.write(0x02C, uart.lcr_h | LCR_H_FEN);
        let mut dues = Vec::new();
        for b in b"hello" {
            match uart.enqueue_rx_paced(*b, 100) {
                RxEnqueue::Accepted { due } => dues.push(due),
                other => panic!("unexpected {other:?}"),
            }
        }
        // Byte N lands at enqueue_tick + N frame times, computed on the exact
        // rational frame length (not on the rounded per-byte value), so the
        // burst does not drift.
        let numer = 10 * 1667 * 125_000_000u64;
        let denom = 4 * UART_REF_CLK_HZ;
        for (i, due) in dues.iter().enumerate() {
            let n = i as u64 + 1;
            assert_eq!(*due, 100 + n * numer / denom, "byte {i}");
        }
        // Nothing arrives at the enqueue tick itself.
        assert_eq!(uart.commit_due_rx(100), 0);
        assert_eq!(uart.commit_due_rx(dues[2]), 3);
        assert_eq!(uart.pending_rx_len(), 2);
    }

    #[test]
    fn phase_accumulator_removes_long_run_drift() {
        // IBRD=1, FBRD=1 → 4*bit_time = 65 ref cycles, deliberately not a
        // whole number of ticks per frame.
        let mut uart = Uart::new();
        uart.write(0x024, 1);
        uart.write(0x028, 1);
        uart.write(0x02C, 0b11 << 5);
        uart.write(0x030, 1 | (1 << 9));
        let mut last = 0u64;
        for i in 0..RX_PENDING_CAP as u64 {
            let RxEnqueue::Accepted { due } = uart.enqueue_rx_paced(b'x', 0) else {
                panic!("expected acceptance");
            };
            last = due;
            let _ = i;
        }
        // Exact expectation: N frames of 10 * 65 * 125e6 / (4 * 48e6) ticks.
        let n = RX_PENDING_CAP as u64;
        let expected = n * 10 * 65 * 125_000_000 / (4 * 48_000_000);
        assert_eq!(last, expected, "cumulative arrival must not drift");
    }

    #[test]
    fn paced_rx_dropped_when_receiver_disabled() {
        let mut uart = Uart::new();
        uart.write(0x024, 26);
        uart.write(0x028, 3);
        // UARTEN clear.
        assert_eq!(uart.enqueue_rx_paced(b'A', 0), RxEnqueue::ReceiverDisabled);
        // UARTEN set but RXE clear.
        uart.write(0x030, 1);
        assert_eq!(uart.enqueue_rx_paced(b'A', 0), RxEnqueue::ReceiverDisabled);
        assert!(!uart.has_pending_rx());
    }

    #[test]
    fn paced_rx_dropped_when_baud_unconfigured() {
        let mut uart = Uart::new();
        uart.write(0x030, 1 | (1 << 9));
        assert_eq!(uart.enqueue_rx_paced(b'A', 0), RxEnqueue::BaudUnconfigured);
        assert!(!uart.has_pending_rx());
        assert_eq!(uart.rx_frame_ticks(), None);
    }

    #[test]
    fn paced_rx_queue_is_capped() {
        let mut uart = uart_115200();
        for _ in 0..RX_PENDING_CAP {
            assert!(matches!(
                uart.enqueue_rx_paced(b'x', 0),
                RxEnqueue::Accepted { .. }
            ));
        }
        let head_due = uart.next_rx_due(0).unwrap();
        assert_eq!(
            uart.enqueue_rx_paced(b'y', 0),
            RxEnqueue::QueueFull {
                retry_tick: head_due
            }
        );
        assert_eq!(uart.pending_rx_len(), RX_PENDING_CAP);
    }

    #[test]
    fn paced_rx_retry_before_commit_keeps_frames_contiguous() {
        let mut uart = uart_115200();
        uart.set_rx_baud_override(Some(125_000));
        let frame = uart.rx_frame_ticks().unwrap();
        for _ in 0..RX_PENDING_CAP {
            uart.enqueue_rx_paced(b'x', 0);
        }
        let now = uart.next_rx_due(0).unwrap();
        let last = uart.rx_pending.back().unwrap().due;
        assert_eq!(
            uart.enqueue_rx_paced(b'y', now),
            RxEnqueue::QueueFull {
                retry_tick: now + 1
            }
        );
        assert_eq!(uart.commit_due_rx(now), 1);
        assert_eq!(
            uart.enqueue_rx_paced(b'y', now + 1),
            RxEnqueue::Accepted { due: last + frame }
        );
    }

    #[test]
    fn disabling_receiver_flushes_the_wire() {
        let mut uart = uart_115200();
        uart.enqueue_rx_paced(b'A', 0);
        assert!(uart.has_pending_rx());
        uart.write(0x030, 1); // clear RXE
        assert!(
            !uart.has_pending_rx(),
            "in-flight bytes must not survive an RX disable"
        );
        // Re-enabling must not resurrect them.
        uart.write(0x030, 1 | (1 << 9));
        uart.commit_due_rx(u64::MAX);
        assert!(uart.read(0x018) & FR_RXFE != 0);
    }

    #[test]
    fn reprogramming_baud_does_not_retime_bytes_already_on_the_wire() {
        let mut uart = uart_115200();
        let RxEnqueue::Accepted { due: first } = uart.enqueue_rx_paced(b'A', 0) else {
            panic!("expected acceptance");
        };
        // Switch to a much slower baud (bigger divisor) mid-flight.
        uart.write(0x024, 260);
        uart.write(0x02c, uart.lcr_h);
        let RxEnqueue::Accepted { due: second } = uart.enqueue_rx_paced(b'B', 0) else {
            panic!("expected acceptance");
        };
        assert_eq!(
            uart.next_rx_due(0),
            Some(first),
            "first byte keeps its slot"
        );
        assert!(
            second - first > 8 * first,
            "second byte must use the newly programmed (10x slower) baud"
        );
    }

    #[test]
    fn baud_override_replaces_register_derived_pacing() {
        let mut uart = uart_115200();
        uart.set_rx_baud_override(Some(9600));
        // 10 bits @ 9600 baud @ 125 MHz.
        assert_eq!(uart.rx_frame_ticks(), Some(10 * 125_000_000 / 9600));
        uart.set_rx_baud_override(None);
        assert_eq!(uart.rx_frame_ticks(), Some(FRAME_TICKS_115200));
        // A zero override is ignored rather than dividing by zero.
        uart.set_rx_baud_override(Some(0));
        assert_eq!(uart.rx_baud_override(), None);
        assert_eq!(uart.rx_frame_ticks(), Some(FRAME_TICKS_115200));
    }

    #[test]
    fn baud_override_paces_without_programmed_divisors() {
        let mut uart = Uart::new();
        uart.write(0x02C, 0b11 << 5);
        uart.write(0x030, 1 | (1 << 9));
        uart.set_rx_baud_override(Some(115_200));
        assert!(matches!(
            uart.enqueue_rx_paced(b'A', 0),
            RxEnqueue::Accepted { .. }
        ));
    }

    #[test]
    fn rx_overrun_sets_oe_and_is_cleared_via_ecr() {
        let mut uart = Uart::new();
        uart.write(0x02C, LCR_H_FEN);
        for i in 0..RX_FIFO_SIZE as u8 {
            uart.inject_rx(i);
        }
        assert_eq!(uart.read(0x004) & RSR_OE, 0, "no overrun yet");
        uart.inject_rx(0xFF);
        assert_eq!(uart.read(0x004) & RSR_OE, RSR_OE);
        assert_eq!(uart.read(0x03C) & INT_OE, INT_OE, "OEIS raised");
        // The FIFO is still full here, so the first UARTDR read reports OE.
        assert_eq!(
            uart.read_dr() & DR_OE,
            DR_OE,
            "OE visible in UARTDR while the FIFO is still full"
        );
        uart.write(0x004, 0); // UARTECR
        assert_eq!(uart.read(0x004), 0);
        assert_eq!(uart.read_dr() & DR_OE, 0);
    }

    #[test]
    fn dr_oe_clears_once_the_rx_fifo_has_space() {
        // UARTDR[11] and UARTRSR.OE have different
        // lifetimes: the TRM clears DR[11] "once there is an empty space in
        // the FIFO", while RSR.OE survives until a UARTECR write. Mirroring
        // RSR into DR unconditionally meant that one oversized paste left
        // *every* later byte flagged, so a driver doing a per-byte
        // `dr & (1<<11)` check never recovered.
        let mut uart = Uart::new();
        uart.write(0x02C, LCR_H_FEN);
        // 40 bytes into a 32-deep FIFO: 8 are lost to overrun.
        for i in 0..40u8 {
            uart.inject_rx(i);
        }
        assert_eq!(uart.read(0x004) & RSR_OE, RSR_OE, "overrun recorded");

        // First read drains a full FIFO → still flagged.
        assert_eq!(uart.read_dr() & DR_OE, DR_OE);
        // Every subsequent read sees a FIFO with space → clean data words,
        // even though UARTRSR.OE is deliberately still asserted.
        for expected in 1..RX_FIFO_SIZE as u32 {
            let dr = uart.read_dr();
            assert_eq!(dr & DR_OE, 0, "stale OE on byte {expected}");
            assert_eq!(dr & 0xFF, expected, "FIFO contents must be intact");
        }
        assert_eq!(
            uart.read(0x004) & RSR_OE,
            RSR_OE,
            "UARTRSR.OE stays sticky until UARTECR — only DR[11] is transient"
        );

        // A clean byte arriving after the drain is not retroactively flagged.
        uart.inject_rx(0xA5);
        let dr = uart.read_dr();
        assert_eq!(dr & 0xFF, 0xA5);
        assert_eq!(dr & DR_OE, 0);
    }

    #[test]
    fn dr_oe_does_not_return_when_the_fifo_merely_refills() {
        // Deriving DR[11] from the sticky
        // UARTRSR.OE — even AND-ed with "FIFO currently full" — is still
        // wrong. The driver idiom this protects (`dr & (1<<11)` per byte)
        // never writes UARTECR, so RSR.OE stays latched for the whole
        // session and the flag comes back every time the FIFO happens to
        // sit at capacity. Under paced receive that is the normal state
        // during a bulk paste: bytes land as fast as firmware drains them.
        // DR[11] must be a non-sticky latch set only by an actual drop.
        let mut uart = Uart::new();
        uart.write(0x02C, LCR_H_FEN);
        for i in 0..RX_FIFO_SIZE as u8 {
            uart.inject_rx(i);
        }
        uart.inject_rx(0xFF); // genuine overrun: this byte is lost
        assert_eq!(uart.read(0x004) & RSR_OE, RSR_OE);
        assert_eq!(uart.read_dr() & DR_OE, DR_OE, "the drop is reported once");

        // Firmware does not write UARTECR (the per-byte idiom never does),
        // so UARTRSR.OE is still asserted from here on.
        // One byte in, one byte out per pass — the steady state of a paced
        // paste, which parks the FIFO right at capacity.
        for expected in 1..=4u32 {
            uart.inject_rx(0xC0);
            assert_eq!(uart.rx_fifo.len(), RX_FIFO_SIZE, "FIFO back at capacity");
            assert_eq!(
                uart.read(0x004) & RSR_OE,
                RSR_OE,
                "UARTRSR.OE is still latched — that is what makes this a trap"
            );
            let dr = uart.read_dr();
            assert_eq!(dr & 0xFF, expected, "next queued byte, undamaged");
            assert_eq!(
                dr & DR_OE,
                0,
                "a full FIFO is not an overrun: nothing was dropped"
            );
        }
    }

    #[test]
    fn dreq_source_trait() {
        let mut uart = Uart::new();
        assert!(uart.tx_dreq()); // TX FIFO empty = space available
        assert!(!uart.rx_dreq()); // RX FIFO empty = no data

        uart.inject_rx(b'X');
        assert!(uart.rx_dreq()); // now has data
    }

    #[test]
    fn reference_clock_changes_programmed_bit_time() {
        let mut uart = Uart::new();
        uart.write(0x024, 67);
        uart.write(0x028, 52);
        assert_eq!(uart.programmed_bit_ticks(), None);
        uart.write(0x02c, 0);
        let old = uart.programmed_bit_ticks().unwrap();
        uart.set_ref_clk_hz(125_000_000);
        let new = uart.programmed_bit_ticks().unwrap();
        assert_eq!(old.0, new.0);
        assert_eq!(new.1, 500_000_000);
    }

    /// RP2040 §4.2.8.
    #[test]
    fn identification_registers() {
        let uart = Uart::new();
        let id = |i| uart.read(0xfe0 + 4 * i);
        assert_eq!(
            std::array::from_fn(|i| id(i as u32)),
            [0x11, 0x10, 0x34, 0, 0x0d, 0xf0, 0x05, 0xb1]
        );
    }

    #[test]
    fn host_drain_reports_wire_bypass() {
        let mut uart = Uart::new();
        uart.write(0, b'Q' as u32);
        assert_eq!(uart.drain_tx(), b"Q");
        assert!(uart.host_drain_bypassed_wire());
    }

    #[test]
    fn fifo_disabled_tx_interrupt_clears_on_holding_register_write() {
        let mut uart = Uart::new();
        uart.write(0x038, 1);
        uart.ris |= INT_TX;
        uart.write(0, b'A' as u32);
        assert_eq!(uart.ris & INT_TX, 0);
    }

    #[test]
    fn fifo_enabled_tx_interrupt_follows_threshold() {
        let mut uart = Uart::new();
        uart.write(0x02c, LCR_H_FEN);
        uart.ris |= INT_TX;
        uart.write(0, b'A' as u32);
        assert_ne!(uart.ris & INT_TX, 0);
        for _ in 0..16 {
            uart.write(0, b'B' as u32);
        }
        assert_eq!(uart.ris & INT_TX, 0);
    }

    #[test]
    fn reset_keeps_only_completed_host_output_and_baud_override() {
        let mut uart = Uart::new();
        uart.tx_output.push(b'A');
        uart.set_rx_baud_override(Some(115_200));
        uart.write(0, b'B' as u32);
        uart.inject_rx(b'C');
        uart.rx_pending.push_back(PendingRx {
            frame: u16::from(b'D'),
            due: 100,
        });
        uart.reset_keep_host_state();
        assert_eq!(uart.drain_tx(), b"A");
        assert_eq!(uart.rx_baud_override(), Some(115_200));
        assert!(uart.rx_fifo.is_empty());
        assert!(uart.rx_pending.is_empty());
    }
}

// RP2040 §§4.2.4.1–2, UARTFR, UARTICR.
#[test]
fn modem_flow_contract() {
    let mut u = Uart::with_sys_clk_hz(125000000).with_tx_wire_enabled();
    u.write(36, 1);
    u.write(44, 0x70);
    u.write(48, 0xc301);
    u.write(52, 0);
    u.write(56, 2);
    for i in 0..4 {
        u.inject_rx(i);
    }
    assert!(u.n_rts());
    u.read_dr();
    assert!(!u.n_rts());
    u.write(0, 1);
    u.write(0, 2);
    u.commit_due_tx(0);
    u.set_n_cts(true);
    assert_eq!(u.read(24) & 9, 8);
    assert_eq!(u.read(64), 2);
    u.write(68, 2);
    assert_eq!(u.read(64), 0);
    u.commit_due_tx(10000);
    assert_eq!(u.next_tx_due(10000), None);
    u.set_n_cts(false);
    assert_eq!(u.next_tx_due(10000), Some(10000));
}

// RP2040 UARTCR.LBE connects the modem pair and the data pair.
#[test]
fn modem_loopback_stops_at_full_holding_register() {
    let mut u = Uart::new();
    u.write(36, 1);
    u.write(44, 0x60);
    u.write(48, 0xc381);
    u.write(0, 42);
    u.commit_due_tx(0);
    u.write(0, 43);
    u.commit_due_tx(u.next_wire_due());
    assert_eq!(u.read(24) & 1, 0);
    assert_eq!(u.next_tx_due(0), None);
    assert_eq!(u.read_dr(), 42);
    assert_eq!(u.read(24) & 1, 1);
    assert_eq!(u.next_tx_due(1), Some(1));
}
