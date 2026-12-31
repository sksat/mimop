//! ARM PL022 SSP (PrimeCell Synchronous Serial Port, revision r1p4).
//!
//! Industry-standard SPI/SSP IP used in RP2040 (SPI0/SPI1), RP2350, and
//! many other SoCs. Frames contain 4–16 data bits.
//!
//! This module provides a pure register-level model: TX/RX FIFO state,
//! status flags, IRQ status, DREQ signaling, and a loopback path. SoC
//! concerns (base address routing, APB alias RMW, host I/O wrappers,
//! scheduler integration) belong in the SoC crate.
//!
//! Implemented registers (offsets from the SSP base):
//! - SSPCR0   (0x00): `SCR[15:8]`, `SPH[7]`, `SPO[6]`, `FRF[5:4]`, `DSS[3:0]`
//! - SSPCR1   (0x04): `SOD[3]`, `MS[2]`, `SSE[1]`, `LBM[0]`
//! - SSPDR    (0x08): TX/RX data FIFO port (16-bit data)
//! - SSPSR    (0x0C): `BSY[4]`, `RFF[3]`, `RNE[2]`, `TNF[1]`, `TFE[0]` (read-only)
//! - SSPCPSR  (0x10): `CPSDVSR[7:0]` (clock prescale divisor, even 2..=254)
//! - SSPIMSC  (0x14): interrupt mask (`TXIM[3]`, `RXIM[2]`, `RTIM[1]`, `RORIM[0]`)
//! - SSPRIS   (0x18): raw interrupt status (read-only)
//! - SSPMIS   (0x1C): masked interrupt status (read-only)
//! - SSPICR   (0x20): interrupt clear (write-1-to-clear `RTIC[1]`, `RORIC[0]`)
//! - SSPDMACR (0x24): DMA control (`TXDMAE[1]`, `RXDMAE[0]`)
//! - PeriphID0-3 / PCellID0-3 (0xFE0..0xFFC): identification (read-only)

use std::collections::VecDeque;

use crate::{DreqSource, InterruptSource, MmioRegisterBlock};

/// FIFO depth (TX and RX), per PL022 / RP2040 datasheet: 8 entries each.
const FIFO_DEPTH: usize = 8;

const CR0_DSS_MASK: u32 = 0x000F; // [3:0] data size select (n+1 bits)
const CR0_FRF_MASK: u32 = 0x0030; // [5:4] frame format
const CR0_SPO: u32 = 1 << 6; // clock polarity
const CR0_SPH: u32 = 1 << 7; // clock phase
const CR0_SCR_SHIFT: u32 = 8; // [15:8] serial clock rate
const CR0_SCR_MASK: u32 = 0xFF00;
const CR0_MASK: u32 = 0xFFFF;

const CR1_LBM: u32 = 1 << 0; // loopback mode
const CR1_SSE: u32 = 1 << 1; // synchronous serial port enable
const CR1_MS: u32 = 1 << 2; // master/slave select (1 = slave)
const CR1_SOD: u32 = 1 << 3; // slave-mode output disable
const CR1_MASK: u32 = 0x000F;

const SR_TFE: u32 = 1 << 0; // TX FIFO empty
const SR_TNF: u32 = 1 << 1; // TX FIFO not full
const SR_RNE: u32 = 1 << 2; // RX FIFO not empty
const SR_RFF: u32 = 1 << 3; // RX FIFO full
const SR_BSY: u32 = 1 << 4; // busy (transferring / TX FIFO not empty)

const CPSR_MASK: u32 = 0x00FF; // CPSDVSR[7:0]

/// Receive overrun.
pub const INT_ROR: u32 = 1 << 0;
/// Receive timeout.
pub const INT_RT: u32 = 1 << 1;
/// RX FIFO at least half full.
pub const INT_RX: u32 = 1 << 2;
/// TX FIFO at least half empty.
pub const INT_TX: u32 = 1 << 3;
const INT_MASK: u32 = 0x000F;
/// Bits writable via SSPICR (only RT and ROR are latched/clearable;
/// RX/TX are dynamic and follow FIFO level).
const ICR_MASK: u32 = INT_ROR | INT_RT;

const DMACR_RXDMAE: u32 = 1 << 0;
const DMACR_TXDMAE: u32 = 1 << 1;
const DMACR_MASK: u32 = 0x0003;

// PrimeCell PL022: PartNumber 0x022, Designer 0x41 (ARM), Revision 0.
const PERIPH_ID: [u32; 4] = [0x22, 0x10, 0x34, 0x00];
const PCELL_ID: [u32; 4] = [0x0D, 0xF0, 0x05, 0xB1];

/// ARM PL022 SSP (SPI) register-level model.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Spi {
    /// TX FIFO (entries are masked to DSS frame width).
    tx_fifo: VecDeque<u16>,
    rx_fifo: VecDeque<u16>,
    cr0: u32,
    cr1: u32,
    cpsr: u32,
    imsc: u32,
    /// Latched raw interrupt status for RT/ROR (RX/TX are dynamic).
    ris_latched: u32,
    dmacr: u32,
    shift: Option<Shift>,
    timeout: Option<Countdown>,
    slave_tx: Option<Option<u16>>,
    external_hz: u64,
    pub unsupported: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Countdown {
    remaining: u64,
    at: u64,
    hz: u64,
}
impl Countdown {
    fn due(&self) -> u64 {
        if self.hz == 0 {
            u64::MAX
        } else {
            self.at.saturating_add(self.remaining.div_ceil(self.hz))
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Shift {
    half: u8,
    halves: u8,
    word: u16,
    bits: u8,
    loopback: bool,
    // Remaining peripheral cycles scaled by sys_hz. Preserve fractional cycles across clock changes.
    remaining: u64,
    at: u64,
    hz: u64,
}

impl Spi {
    pub fn defer(&mut self, n: u64) {
        // A slave cannot finish a frame after missing external clock edges.
        self.slave_tx = None;
        if let Some(t) = &mut self.timeout {
            t.at = t.at.saturating_add(n);
        }
        if let Some(s) = &mut self.shift {
            s.at = s.at.saturating_add(n);
        }
    }
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the SSP is enabled (SSE).
    pub fn is_enabled(&self) -> bool {
        self.cr1 & CR1_SSE != 0
    }

    /// Whether loopback mode is active (LBM).
    pub fn is_loopback(&self) -> bool {
        self.cr1 & CR1_LBM != 0
    }

    /// Whether configured as slave (MS = 1) rather than master.
    pub fn is_slave(&self) -> bool {
        self.cr1 & CR1_MS != 0
    }

    /// Whether slave-mode output is disabled (SOD). Only meaningful in slave
    /// mode; when set, the slave's TX (MISO) line is not driven.
    pub fn slave_output_disabled(&self) -> bool {
        self.cr1 & CR1_SOD != 0
    }

    /// Data frame size in bits (DSS + 1), in 4..=16.
    pub fn frame_bits(&self) -> u32 {
        (self.cr0 & CR0_DSS_MASK) + 1
    }

    /// Frame format (FRF): 0 = Motorola SPI, 1 = TI SSI, 2 = National Microwire.
    pub fn frame_format(&self) -> u32 {
        (self.cr0 & CR0_FRF_MASK) >> 4
    }

    /// Serial clock rate divisor SCR (0..=255).
    pub fn scr(&self) -> u32 {
        (self.cr0 & CR0_SCR_MASK) >> CR0_SCR_SHIFT
    }

    /// Clock polarity (SPO): idle clock level for Motorola SPI mode.
    pub fn clock_polarity(&self) -> bool {
        self.cr0 & CR0_SPO != 0
    }

    /// Clock phase (SPH): data capture edge for Motorola SPI mode.
    pub fn clock_phase(&self) -> bool {
        self.cr0 & CR0_SPH != 0
    }

    /// Clock prescale divisor CPSDVSR (even, 2..=254). 0 means unconfigured.
    pub fn cpsdvsr(&self) -> u32 {
        self.cpsr & CPSR_MASK
    }

    /// Bit period in peripheral (sspclk) cycles: CPSDVSR * (1 + SCR).
    ///
    /// Returns `None` when CPSDVSR is 0 (no valid clock configured).
    pub fn bit_cycles(&self) -> Option<u32> {
        let cpsdvsr = self.cpsdvsr();
        if cpsdvsr == 0 {
            return None;
        }
        Some(cpsdvsr * (1 + self.scr()))
    }

    /// Full frame transfer time in sspclk cycles: bit period * frame bits.
    ///
    /// Returns `None` when no valid clock is configured.
    pub fn frame_cycles(&self) -> Option<u32> {
        Some(self.bit_cycles()? * self.frame_bits())
    }

    /// Mask a value to the current frame width.
    fn frame_mask(&self) -> u16 {
        let bits = self.frame_bits();
        if bits >= 16 {
            0xFFFF
        } else {
            ((1u32 << bits) - 1) as u16
        }
    }

    /// RX FIFO has data available (for DMA RX DREQ).
    pub fn rx_available(&self) -> bool {
        !self.rx_fifo.is_empty()
    }

    /// TX FIFO has space available (for DMA TX DREQ).
    pub fn tx_space_available(&self) -> bool {
        self.tx_fifo.len() < FIFO_DEPTH
    }

    /// Whether RX DMA is enabled (RXDMAE).
    pub fn rx_dma_enabled(&self) -> bool {
        self.dmacr & DMACR_RXDMAE != 0
    }

    /// Whether TX DMA is enabled (TXDMAE).
    pub fn tx_dma_enabled(&self) -> bool {
        self.dmacr & DMACR_TXDMAE != 0
    }

    /// Dynamic interrupt level: RX (half full) / TX (half empty) follow the
    /// FIFO occupancy; RT/ROR are latched in `ris_latched`.
    fn dynamic_ris(&self) -> u32 {
        let mut ris = self.ris_latched;
        // TXIM: set while TX FIFO is half empty or less (<= half full).
        if self.tx_fifo.len() <= FIFO_DEPTH / 2 {
            ris |= INT_TX;
        }
        // RXIM: set while RX FIFO is half full or more.
        if self.rx_fifo.len() >= FIFO_DEPTH / 2 {
            ris |= INT_RX;
        }
        ris
    }

    /// Raw interrupt status (SSPRIS).
    pub fn ris(&self) -> u32 {
        self.dynamic_ris()
    }

    /// Masked interrupt status (SSPMIS = RIS & IMSC).
    pub fn mis(&self) -> u32 {
        self.dynamic_ris() & self.imsc
    }

    /// Whether an interrupt source can drive the SSP line.
    pub fn has_irq_enabled(&self) -> bool {
        self.imsc != 0
    }

    /// Whether any masked interrupt is pending.
    pub fn has_pending_interrupt(&self) -> bool {
        self.imsc != 0 && self.mis() != 0
    }

    /// Read a register. Non-destructive (SSPDR peeks the RX FIFO front).
    /// Use [`Spi::read_dr`] for the destructive DR read.
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0x00 => self.cr0,
            0x04 => self.cr1,
            0x08 => self.rx_fifo.front().copied().unwrap_or(0) as u32,
            0x0C => self.status(),
            0x10 => self.cpsr,
            0x14 => self.imsc,
            0x18 => self.ris(),
            0x1C => self.mis(),
            0x20 => 0, // SSPICR reads as 0
            0x24 => self.dmacr,
            0xFE0..=0xFEC => PERIPH_ID[((offset - 0xFE0) / 4) as usize],
            0xFF0..=0xFFC => PCELL_ID[((offset - 0xFF0) / 4) as usize],
            _ => 0,
        }
    }

    /// Compute SSPSR (status register).
    fn status(&self) -> u32 {
        let mut sr = 0u32;
        if self.tx_fifo.is_empty() {
            sr |= SR_TFE;
        }
        if self.tx_fifo.len() < FIFO_DEPTH {
            sr |= SR_TNF;
        }
        if !self.rx_fifo.is_empty() {
            sr |= SR_RNE;
        }
        if self.rx_fifo.len() >= FIFO_DEPTH {
            sr |= SR_RFF;
        }
        // BSY: busy whenever TX FIFO is not empty (a frame is in flight).
        if !self.tx_fifo.is_empty() || self.shift.is_some() || self.slave_tx.is_some() {
            sr |= SR_BSY;
        }
        sr
    }

    /// Read SSPDR, popping from the RX FIFO.
    pub fn read_dr(&mut self) -> u32 {
        self.timeout = None;
        let word = self.rx_fifo.pop_front().unwrap_or(0);
        if !self.rx_available() {
            self.ris_latched &= !INT_RT;
        }
        word.into()
    }

    /// Write a register.
    ///
    /// Returns `Some(frame)` when a data frame was pushed to the TX FIFO
    /// (masked to the current DSS width), for trace recording.
    pub fn write(&mut self, offset: u32, value: u32) -> Option<u16> {
        match offset {
            0x00 => {
                self.cr0 = value & CR0_MASK;
                None
            }
            0x04 => {
                if self.is_enabled() && (self.cr1 ^ value) & CR1_MS != 0 {
                    self.unsupported = Some("unsupported: PL022 MS change while enabled".into());
                }
                self.cr1 = value & CR1_MASK;
                if !self.is_enabled() {
                    self.timeout = None;
                    self.slave_tx = None;
                }
                None
            }
            0x08 => self.write_dr(value),
            0x10 => {
                // CPSDVSR: only even values are valid; LSB reads back as 0.
                self.cpsr = value & CPSR_MASK & !1;
                None
            }
            0x14 => {
                self.imsc = value & INT_MASK;
                None
            }
            0x20 => {
                // SSPICR: write-1-to-clear for RT/ROR only.
                self.ris_latched &= !(value & ICR_MASK);
                None
            }
            0x24 => {
                self.dmacr = value & DMACR_MASK;
                None
            }
            _ => None,
        }
    }

    /// Write a frame to the TX FIFO.
    fn write_dr(&mut self, value: u32) -> Option<u16> {
        let frame = (value as u16)
            & if self.frame_format() == 2 && !self.is_slave() {
                255
            } else {
                self.frame_mask()
            };
        if self.tx_fifo.len() < FIFO_DEPTH {
            self.tx_fifo.push_back(frame);
            Some(frame)
        } else {
            // FIFO full: frame dropped.
            None
        }
    }

    pub fn check_access(&mut self, off: u32, _value: Option<u32>) -> bool {
        if !matches!(
            off,
            0 | 4 | 8 | 12 | 16 | 20 | 24 | 28 | 32 | 36 | 0xfe0..=0xffc
        ) {
            self.unsupported = Some(format!("unsupported: PL022 register {off:#x}"));
        }
        self.unsupported.is_none()
    }

    fn timer(&mut self, now: u64, sys: u64, hz: u64) {
        // RP2040 §4.4.3.7: it counts while SSPCLK is idle.
        if !self.is_enabled()
            || !self.rx_available()
            || self.shift.is_some()
            || self.slave_tx.is_some()
            || self.ris_latched & INT_RT != 0
        {
            self.timeout = None;
            return;
        }
        let (cycles, rate) = if self.is_slave() {
            (32, self.external_hz)
        } else {
            (32 * u64::from(self.bit_cycles().unwrap_or(0)), hz)
        };
        if cycles == 0 {
            return;
        }
        let t = self.timeout.get_or_insert(Countdown {
            at: now,
            remaining: cycles * sys,
            hz: rate,
        });
        t.remaining = t
            .remaining
            .saturating_sub(now.saturating_sub(t.at).saturating_mul(t.hz));
        t.at = now;
        t.hz = rate;
        if t.remaining == 0 {
            self.timeout = None;
            self.set_rx_timeout();
        }
    }
    pub fn due(&self) -> u64 {
        self.shift_due()
            .min(self.timeout.as_ref().map_or(u64::MAX, Countdown::due))
    }
    fn shift_due(&self) -> u64 {
        if self.unsupported.is_some() {
            return 0;
        }
        self.shift
            .as_ref()
            .filter(|s| s.hz != 0)
            .map_or(u64::MAX, |s| {
                s.at.saturating_add(s.remaining.div_ceil(s.hz))
            })
    }
    pub fn next_event(&self, stable: Option<u64>) -> u64 {
        if let Some(t) = stable
            && (self.shift.as_ref().is_some_and(|s| t > s.at)
                || self.timeout.as_ref().is_some_and(|s| t > s.at))
        {
            return self.due().min(t);
        }
        self.due()
    }
    pub fn tx_msb(&self) -> bool {
        if let Some(Some(word)) = self.slave_tx {
            return word & (1 << (self.frame_bits() - 1)) != 0;
        }
        let Some(s) = &self.shift else { return false };
        let bit = match self.frame_format() {
            1 => s.bits.saturating_sub((s.halves - s.half).div_ceil(2)),
            2 => s.half / 2,
            _ => 0,
        };
        bit < s.bits && s.word & (1 << (s.bits - 1 - bit)) != 0
    }
    pub fn signals(&self) -> (bool, bool, bool) {
        let active = self.shifting();
        let Some(s) = &self.shift else {
            return (
                self.frame_format() == 0 && self.clock_polarity(),
                self.frame_format() != 1,
                self.frame_format() == 0,
            );
        };
        match self.frame_format() {
            1 => {
                let left = s.halves - s.half;
                (
                    s.half.is_multiple_of(2),
                    left > 2 * s.bits || (left <= 2 && !self.tx_fifo.is_empty()),
                    left <= 2 * s.bits,
                )
            }
            2 => (!s.half.is_multiple_of(2), false, s.half < 16),
            _ => (self.clock_polarity() != active, !active, true),
        }
    }
    pub(crate) fn selected(&self) -> bool {
        self.slave_tx.is_some()
    }
    pub(crate) fn slave_driving(&self) -> bool {
        self.slave_tx.flatten().is_some() && !self.slave_output_disabled()
    }
    pub(crate) fn select_slave(&mut self, hz: u64, peri: u64) {
        if !self.is_slave()
            || !self.is_enabled()
            || self.frame_format() == 3
            || self.frame_bits() < 4
            || hz == 0
            || hz.saturating_mul(12) > peri
        {
            self.unsupported =
                Some("unsupported: PL022 slave configuration or SSPCLK < 12 * SSPCLKIN".into());
            return;
        }
        self.external_hz = hz;
        self.slave_tx = Some(if self.frame_format() == 2 {
            None
        } else {
            self.tx_fifo.pop_front()
        });
    }
    pub(crate) fn microwire_phase(&self) -> Option<(u8, u16)> {
        self.shift
            .as_ref()
            .filter(|_| self.frame_format() == 2)
            .map(|s| (s.half, s.word))
    }
    pub(crate) fn control(&mut self, word: u16) {
        if self.selected() {
            self.push_rx(word & 255);
        }
    }
    pub(crate) fn turnaround(&mut self) {
        if self.selected() {
            self.slave_tx = Some(self.tx_fifo.pop_front());
        }
    }
    pub(crate) fn finish_slave(&mut self, word: u16) -> Option<u16> {
        let tx = self.slave_tx.take()?;
        if self.frame_format() != 2 {
            self.push_rx(word & self.frame_mask());
        }
        tx.filter(|_| !self.slave_output_disabled())
    }
    pub fn shifting(&self) -> bool {
        self.shift.is_some()
    }
    pub fn sync(&mut self, now: u64, sys: u64, hz: u64, mut exchange: impl FnMut(u16, u8) -> u16) {
        self.timer(now, sys, hz);
        let period = u64::from(self.bit_cycles().unwrap_or(0)) * sys;
        let micro = self.frame_format() == 2;
        let last = self.tx_fifo.is_empty();
        let mut continuous = false;
        let mut credit = 0;
        if let Some(s) = &mut self.shift {
            let elapsed = now.saturating_sub(s.at).saturating_mul(s.hz);
            s.at = now;
            s.hz = hz;
            if elapsed < s.remaining {
                s.remaining -= elapsed;
                return;
            }
            credit = elapsed - s.remaining;
            // §4.4.3.14: continuous frames turn around at the falling edge.
            // A single FSS rises a full period after the last rising edge.
            if micro && last && s.half + 1 == s.halves && s.halves.is_multiple_of(2) {
                s.halves += 1;
            }
            if s.halves > 0 && s.half + 1 < s.halves {
                s.half += 1;
                s.remaining = (period / 2).saturating_sub(credit).max(1);
                return;
            }
            let rx = if s.loopback {
                s.word
            } else {
                exchange(s.word, s.bits)
            };
            self.shift = None;
            self.push_rx(rx & self.frame_mask());
            self.timer(now, sys, hz);
            continuous = true;
        }
        if self.is_enabled()
            && self.is_slave()
            && (self.is_loopback() || self.frame_format() == 3 || self.frame_bits() < 4)
        {
            self.unsupported = Some("unsupported: PL022 slave loopback, format or DSS".into());
        }
        if !self.is_enabled() || self.is_slave() || self.tx_fifo.is_empty() {
            return;
        }
        let reason = match self.frame_format() {
            3 => Some("reserved format"),
            2 if self.is_loopback() => Some("Microwire internal loopback"),
            _ if self.frame_bits() < 4 => Some("invalid DSS"),
            _ if self.cpsr == 0 => Some("invalid CPSDVSR"),
            _ => None,
        };
        if let Some(r) = reason {
            self.unsupported = Some(format!("unsupported: PL022 {r}"));
            return;
        }
        // RP2040 §§4.4.3.8–13: TI initial sync, Motorola SPH=0 FSS pulse between words.
        let extra = if self.frame_format() == 2 {
            false
        } else if self.frame_format() == 1 {
            !continuous
        } else {
            continuous && !self.clock_phase()
        };
        let cycles = self.frame_cycles().unwrap() + u32::from(extra) * self.bit_cycles().unwrap();
        let halves = if micro {
            2 * (9 + self.frame_bits() as u8)
        } else if self.frame_format() == 1 && !self.is_loopback() {
            2 * (self.frame_bits() as u8 + u8::from(extra))
        } else {
            0
        };
        self.shift = Some(Shift {
            half: 0,
            halves,
            word: self.tx_fifo.pop_front().unwrap() & if micro { 255 } else { self.frame_mask() },
            bits: if micro { 8 } else { self.frame_bits() as u8 },
            loopback: self.is_loopback(),
            at: now,
            hz,
            remaining: (if halves > 0 {
                period / 2
            } else {
                u64::from(cycles) * sys
            })
            .saturating_sub(credit)
            .max(1),
        });
    }

    /// Drain all queued TX frames (e.g. to deliver to an external device).
    pub fn drain_tx(&mut self) -> Vec<u16> {
        self.tx_fifo.drain(..).collect()
    }

    /// Inject a frame into the RX FIFO (external device response / replay).
    /// Masks to the current frame width. Latches ROR on overflow.
    pub fn inject_rx(&mut self, frame: u16) {
        self.push_rx(frame & self.frame_mask());
    }
    fn push_rx(&mut self, frame: u16) {
        self.timeout = None;
        if self.rx_fifo.len() < FIFO_DEPTH {
            self.rx_fifo.push_back(frame);
        } else {
            self.ris_latched |= INT_ROR;
        }
    }

    /// Latch the receive-timeout interrupt (RTIM). Used by the SoC scheduler
    /// when the RX FIFO has been non-empty and idle past the timeout.
    pub fn set_rx_timeout(&mut self) {
        if !self.rx_fifo.is_empty() {
            self.ris_latched |= INT_RT;
        }
    }
}

impl MmioRegisterBlock for Spi {
    fn read_reg(&self, offset: u32) -> u32 {
        self.read(offset)
    }

    fn write_reg(&mut self, offset: u32, value: u32) {
        self.write(offset, value);
    }
}

impl InterruptSource for Spi {
    fn pending_irq_bits(&self) -> u32 {
        self.mis()
    }
}

// RP2040 §4.4.3.16: disabling the SSP drops both requests without flushing either FIFO.
impl DreqSource for Spi {
    fn tx_dreq(&self) -> bool {
        self.tx_dma_enabled() && self.is_enabled() && self.tx_space_available()
    }

    fn rx_dreq(&self) -> bool {
        self.rx_dma_enabled() && self.is_enabled() && self.rx_available()
    }
}

impl mimop::state::RestoreState for Spi {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.tx_fifo.len() <= FIFO_DEPTH
            && self.rx_fifo.len() <= FIFO_DEPTH
            && self.cpsr & !CPSR_MASK == 0
            && self.cpsr & 1 == 0
            && self.cr0 & !CR0_MASK == 0
            && self.cr1 & !CR1_MASK == 0
            && self.dmacr & !DMACR_MASK == 0
            && self.imsc & !INT_MASK == 0
            && self.shift.as_ref().is_none_or(|s| {
                (4..=16).contains(&s.bits)
                    && (s.halves == 0 && s.half == 0 || s.half < s.halves && s.halves <= 51)
                    && s.remaining > 0
                    && s.remaining <= 17 * 254 * 256 * 150_000_000u64
                    && u32::from(s.word) < 1 << s.bits
            })
        {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "Spi FIFO or register state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enable the SSP in loopback master mode with an 8-bit frame.
    fn enable_loopback_8bit(spi: &mut Spi) {
        // DSS = 7 -> 8-bit frames.
        spi.write(0x00, 0x07);
        // SSE | LBM.
        spi.write(0x04, CR1_SSE | CR1_LBM);
    }

    #[test]
    fn timed_shift_and_clock_gate() {
        let mut s = Spi::new();
        enable_loopback_8bit(&mut s);
        s.write(16, 2);
        s.write(0x24, 3);
        s.write(8, 42);
        s.sync(0, 100, 100, |_, _| 0);
        assert_eq!(s.read(12), SR_BSY | SR_TFE | SR_TNF);
        assert_eq!(s.due(), 16);
        for i in 0..8 {
            s.write(8, i);
        }
        assert!(!s.tx_dreq());
        s.sync(4, 100, 0, |_, _| 0);
        assert_eq!(s.due(), u64::MAX);
        s.sync(20, 100, 50, |_, _| 0);
        assert_eq!(s.due(), 44);
        s.sync(43, 100, 50, |_, _| 0);
        assert!(!s.rx_dreq());
        s.sync(44, 100, 50, |_, _| 0);
        assert!(s.rx_dreq() && s.tx_dreq());
        assert_eq!(s.read_dr(), 42);
        assert_eq!(s.due(), 80);
        s.write(4, 0);
        s.sync(80, 100, 50, |_, _| 0);
        assert!(!s.rx_dreq() && !s.tx_dreq());
        assert!(s.rx_available());
        assert_eq!(s.due(), u64::MAX);
        assert_ne!(s.read(12) & SR_BSY, 0);
    }

    #[test]
    fn format_intervals_and_unsupported_modes() {
        for (cr0, first, second) in [(7, 16, 34), (0x87, 16, 32), (0xc7, 16, 32), (0x17, 18, 34)] {
            let mut s = Spi::new();
            s.write(0, cr0);
            s.write(4, 3);
            s.write(16, 2);
            s.write(8, 11);
            s.write(8, 22);
            s.sync(0, 1, 1, |_, _| unreachable!());
            assert_eq!(s.due(), first);
            s.sync(first, 1, 1, |_, _| unreachable!());
            assert_eq!(s.read_dr(), 11);
            assert_eq!(s.due(), second);
            s.sync(second, 1, 1, |_, _| unreachable!());
            assert_eq!(s.read_dr(), 22);
            assert_eq!(s.due(), u64::MAX);
        }
        for (cr0, cr1, reason) in [(0x37, 2, "reserved"), (0, 2, "DSS")] {
            let mut s = Spi::new();
            s.write(0, cr0);
            s.write(4, cr1);
            s.write(16, 2);
            s.sync(0, 1, 1, |_, _| 0);
            assert!(s.unsupported.is_none());
            s.write(8, 0);
            s.sync(1, 1, 1, |_, _| 0);
            assert!(s.unsupported.unwrap().contains(reason));
        }
    }

    #[test]
    fn default_state() {
        let spi = Spi::new();
        assert!(!spi.is_enabled());
        // TX empty + not full, RX empty.
        let sr = spi.read(0x0C);
        assert!(sr & SR_TFE != 0, "TFE should be set when empty");
        assert!(sr & SR_TNF != 0, "TNF should be set when not full");
        assert!(sr & SR_RNE == 0, "RNE clear when empty");
        assert!(sr & SR_RFF == 0, "RFF clear when empty");
        assert!(sr & SR_BSY == 0, "BSY clear when idle");
    }

    #[test]
    fn cr0_field_decode() {
        let mut spi = Spi::new();
        // DSS=15 (16-bit), FRF=1 (TI), SPO=1, SPH=1, SCR=0x0A.
        spi.write(0x00, 0x0A00 | CR0_SPH | CR0_SPO | (1 << 4) | 0x0F);
        assert_eq!(spi.frame_bits(), 16);
        assert_eq!(spi.frame_format(), 1);
        assert_eq!(spi.scr(), 0x0A);
    }

    #[test]
    fn dss_4bit_frame_masking() {
        let mut spi = Spi::new();
        // DSS=3 -> 4-bit frames, loopback enabled.
        spi.write(0x00, 0x03);
        spi.write(0x04, CR1_SSE | CR1_LBM);
        assert_eq!(spi.frame_bits(), 4);
        // Write 0xAB: only low 4 bits (0xB) should survive.
        let pushed = spi.write(0x08, 0xAB);
        assert_eq!(pushed, Some(0x0B));
        spi.write(16, 2);
        spi.sync(0, 1, 1, |_, _| 0);
        spi.sync(8, 1, 1, |_, _| 0);
        assert_eq!(spi.read_dr(), 0x0B);
    }

    #[test]
    fn loopback_roundtrip() {
        let mut spi = Spi::new();
        enable_loopback_8bit(&mut spi);

        // Write three frames; complete at 16, 34, 52.
        for b in [0x12u32, 0x34, 0x56] {
            spi.write(0x08, b);
        }
        spi.write(16, 2);
        for t in [0, 16, 34, 52] {
            spi.sync(t, 1, 1, |_, _| 0);
        }
        // TX FIFO drained by loopback completion -> empty.
        let sr = spi.read(0x0C);
        assert!(sr & SR_TFE != 0, "TX should be empty after loopback");
        assert!(sr & SR_RNE != 0, "RX should have data");

        assert_eq!(spi.read_dr(), 0x12);
        assert_eq!(spi.read_dr(), 0x34);
        assert_eq!(spi.read_dr(), 0x56);
        assert!(spi.read(0x0C) & SR_RNE == 0, "RX empty after draining");
    }

    #[test]
    fn no_loopback_keeps_tx() {
        let mut spi = Spi::new();
        // DSS=7, enable but NO loopback.
        spi.write(0x00, 0x07);
        spi.write(0x04, CR1_SSE);
        spi.write(0x08, 0x99);
        // Without loopback, frame stays in TX, no RX, BSY set.
        let sr = spi.read(0x0C);
        assert!(sr & SR_TFE == 0, "TX not empty");
        assert!(sr & SR_BSY != 0, "BSY set while TX pending");
        assert!(sr & SR_RNE == 0, "no RX data without loopback");
        assert_eq!(spi.drain_tx(), vec![0x99]);
    }

    #[test]
    fn status_flag_transitions_fill_and_drain() {
        let mut spi = Spi::new();
        // Enable, no loopback, so TX accumulates.
        spi.write(0x00, 0x07);
        spi.write(0x04, CR1_SSE);

        for i in 0..FIFO_DEPTH as u32 {
            spi.write(0x08, i);
        }
        let sr = spi.read(0x0C);
        assert!(sr & SR_TNF == 0, "TNF clear when TX full");
        assert!(sr & SR_TFE == 0, "TFE clear when TX full");

        // Extra write is dropped.
        assert_eq!(spi.write(0x08, 0xFF), None);
        assert_eq!(spi.drain_tx().len(), FIFO_DEPTH);
        assert!(spi.read(0x0C) & SR_TFE != 0, "TFE set after drain");
    }

    #[test]
    fn rx_full_flag_and_overrun() {
        let mut spi = Spi::new();
        spi.write(0x00, 0x07); // 8-bit
        for i in 0..FIFO_DEPTH as u16 {
            spi.inject_rx(i);
        }
        assert!(spi.read(0x0C) & SR_RFF != 0, "RFF set when RX full");
        // No overrun yet.
        assert!(spi.ris() & INT_ROR == 0);
        // One more inject -> overrun latched.
        spi.inject_rx(0xFF);
        assert!(spi.ris() & INT_ROR != 0, "ROR set on overflow");
    }

    #[test]
    fn interrupt_raw_masked_and_clear() {
        let mut spi = Spi::new();
        spi.write(0x00, 0x07);
        // Force a receive overrun to get a latched, clearable interrupt.
        for _ in 0..(FIFO_DEPTH + 1) {
            spi.inject_rx(0x01);
        }
        // RIS shows ROR; with mask off, MIS is 0.
        assert!(spi.ris() & INT_ROR != 0);
        assert_eq!(spi.mis() & INT_ROR, 0, "masked out when IMSC=0");
        assert!(!spi.has_pending_interrupt() || spi.mis() & INT_ROR == 0);

        // Enable ROR mask -> MIS shows it.
        spi.write(0x14, INT_ROR);
        assert!(
            spi.mis() & INT_ROR != 0,
            "ROR visible in MIS when masked in"
        );

        spi.write(0x20, INT_ROR);
        assert_eq!(spi.ris() & INT_ROR, 0, "ROR cleared via ICR");
    }

    #[test]
    fn pending_interrupt_matches_mis_across_masks_and_fifo_levels() {
        let mut spi = Spi::new();
        for rx_count in [0, 3, 4, FIFO_DEPTH, FIFO_DEPTH + 1] {
            for tx_count in [0, 3, 4, FIFO_DEPTH] {
                spi.rx_fifo.clear();
                spi.tx_fifo.clear();
                spi.ris_latched = 0;
                for _ in 0..rx_count {
                    spi.inject_rx(0x42);
                }
                for _ in 0..tx_count {
                    spi.tx_fifo.push_back(0x42);
                }
                for mask in 0..=INT_MASK {
                    spi.write(0x14, mask);
                    assert_eq!(spi.has_pending_interrupt(), spi.mis() != 0);
                }
            }
        }
    }

    #[test]
    fn tx_interrupt_is_dynamic() {
        let mut spi = Spi::new();
        spi.write(0x00, 0x07);
        spi.write(0x04, CR1_SSE); // no loopback
        spi.write(0x14, INT_TX); // mask in TX interrupt

        // Empty TX -> TXIM asserted (half empty or less).
        assert!(spi.mis() & INT_TX != 0, "TXIM set when TX empty");

        // Fill past half (>4 entries) -> TXIM deasserts.
        for i in 0..(FIFO_DEPTH as u32) {
            spi.write(0x08, i);
        }
        assert_eq!(
            spi.mis() & INT_TX,
            0,
            "TXIM clear when TX more than half full"
        );
    }

    #[test]
    fn rx_interrupt_is_dynamic() {
        let mut spi = Spi::new();
        spi.write(0x00, 0x07);
        spi.write(0x14, INT_RX); // mask in RX interrupt
        assert_eq!(spi.mis() & INT_RX, 0, "RXIM clear when RX empty");

        // Fill to half (4 entries) -> RXIM asserts.
        for i in 0..(FIFO_DEPTH as u16 / 2) {
            spi.inject_rx(i);
        }
        assert!(spi.mis() & INT_RX != 0, "RXIM set when RX half full");
    }

    #[test]
    fn rx_timeout_latch() {
        let mut spi = Spi::new();
        spi.write(0x14, INT_RT);
        // No data -> timeout has no effect.
        spi.set_rx_timeout();
        assert_eq!(spi.ris() & INT_RT, 0);
        // With data -> RT latches.
        spi.inject_rx(0x55);
        spi.set_rx_timeout();
        assert!(spi.mis() & INT_RT != 0, "RT set with pending RX data");
        // Cleared via ICR.
        spi.write(0x20, INT_RT);
        assert_eq!(spi.ris() & INT_RT, 0);
    }

    #[test]
    fn cpsdvsr_forces_even() {
        let mut spi = Spi::new();
        spi.write(0x10, 0x4F); // odd 79
        assert_eq!(spi.cpsdvsr(), 0x4E, "LSB forced to 0 (even)");
        spi.write(0x10, 100);
        assert_eq!(spi.cpsdvsr(), 100);
    }

    #[test]
    fn bit_and_frame_time() {
        let mut spi = Spi::new();
        // SCR=9 (CR0[15:8]), DSS=7 (8-bit).
        spi.write(0x00, (9 << 8) | 0x07);
        // CPSDVSR=2.
        spi.write(0x10, 2);
        // bit period = CPSDVSR * (1 + SCR) = 2 * 10 = 20.
        assert_eq!(spi.bit_cycles(), Some(20));
        // frame = 20 * 8 bits = 160.
        assert_eq!(spi.frame_cycles(), Some(160));

        // CPSDVSR=0 -> no valid clock.
        let mut spi2 = Spi::new();
        spi2.write(0x00, 0x07);
        assert_eq!(spi2.bit_cycles(), None);
        assert_eq!(spi2.frame_cycles(), None);
    }

    #[test]
    fn dma_enable_bits() {
        let mut spi = Spi::new();
        assert!(!spi.tx_dma_enabled());
        assert!(!spi.rx_dma_enabled());
        spi.write(0x24, DMACR_TXDMAE | DMACR_RXDMAE);
        assert!(spi.tx_dma_enabled());
        assert!(spi.rx_dma_enabled());
        assert_eq!(spi.read(0x24), DMACR_TXDMAE | DMACR_RXDMAE);
    }

    #[test]
    fn identification_registers() {
        let spi = Spi::new();
        assert_eq!(spi.read(0xFE0), 0x22, "PeriphID0 part number");
        assert_eq!(spi.read(0xFF0), 0x0D);
        assert_eq!(spi.read(0xFF4), 0xF0);
        assert_eq!(spi.read(0xFF8), 0x05);
        assert_eq!(spi.read(0xFFC), 0xB1);
    }

    #[test]
    fn mmio_trait_roundtrip() {
        let mut spi = Spi::new();
        spi.write_reg(0x00, 0x07);
        spi.write_reg(0x04, CR1_SSE | CR1_LBM);
        spi.write_reg(0x08, 0x77);
        spi.write(16, 2);
        spi.sync(0, 1, 1, |_, _| 0);
        spi.sync(16, 1, 1, |_, _| 0);
        assert_eq!(spi.read_reg(0x0C) & SR_RNE, SR_RNE, "loopback RX populated");
    }

    #[test]
    fn interrupt_source_trait() {
        let mut spi = Spi::new();
        spi.write(0x00, 0x07);
        spi.write(0x14, INT_RX);
        for i in 0..(FIFO_DEPTH as u16 / 2) {
            spi.inject_rx(i);
        }
        assert_eq!(spi.pending_irq_bits(), INT_RX);
    }

    #[test]
    fn dreq_source_trait() {
        let mut spi = Spi::new();
        assert!(!spi.tx_dreq());
        spi.write(0x24, 3);
        assert!(!spi.tx_dreq());
        spi.write(4, 2);
        assert!(spi.tx_dreq(), "TX empty -> space available");
        assert!(!spi.rx_dreq(), "RX empty -> no data");
        spi.write(0x00, 0x07);
        spi.inject_rx(0x01);
        assert!(spi.rx_dreq());
    }
}

#[cfg(test)]
mod irq_enabled_tests {
    use super::*;
    #[test]
    fn mask_controls_irq_enable_hint() {
        let mut spi = Spi::new();
        assert!(!spi.has_irq_enabled());
        spi.write(0x14, INT_RX);
        assert!(spi.has_irq_enabled());
        spi.write(0x14, 0);
        assert!(!spi.has_irq_enabled());
    }
}

// RP2040 §4.4.3, SSPIMSC.RTIM and SSPICR.RTIC.
#[test]
fn timeout_follows_reads_and_leaves_dma_level() {
    let mut s = Spi::new();
    for (off, value) in [(0, 7), (4, 3), (16, 2), (36, 1), (8, 1), (8, 2)] {
        s.write(off, value);
    }
    // The second frame ends at 34 and starts the period again.
    for t in [0, 16, 34, 80, 97] {
        s.sync(t, 1, 1, |_, _| 0);
    }
    assert_eq!(s.ris() & 2, 0);
    s.sync(98, 1, 1, |_, _| 0);
    assert_eq!(s.ris() & 2, 2);
    assert_eq!(s.mis(), 0);
    s.write(20, 2);
    assert_eq!(s.mis(), 2);
    s.write(32, 2);
    assert!(s.rx_dreq());
    s.sync(98, 1, 1, |_, _| 0);
    s.sync(110, 1, 1, |_, _| 0);
    s.read_dr();
    s.sync(110, 1, 1, |_, _| 0);
    assert_eq!(s.due(), 174);
    s.sync(174, 1, 1, |_, _| 0);
    assert_eq!(s.mis(), 2);
    s.read_dr();
    assert_eq!(s.mis(), 0);
    assert!(!s.rx_dreq());
}

// RP2040 §4.4.3.7: SSPCLK runs during the frame, so no timeout can expire in it.
#[test]
fn a_frame_stops_the_receive_timeout() {
    let mut s = Spi::new();
    for (off, value) in [(0, 15), (4, 3), (16, 2), (8, 1)] {
        s.write(off, value);
    }
    s.sync(0, 1, 1, |_, _| 0);
    s.sync(32, 1, 1, |_, _| 0);
    assert_eq!(s.due(), 96);
    s.sync(90, 1, 1, |_, _| 0);
    s.write(8, 2);
    s.sync(90, 1, 1, |_, _| 0);
    s.sync(96, 1, 1, |_, _| 0);
    assert_eq!(s.due(), 122);
    s.sync(122, 1, 1, |_, _| 0);
    assert_eq!(s.ris() & 2, 0);
    assert_eq!(s.due(), 186);
    s.sync(186, 1, 1, |_, _| 0);
    assert_eq!(s.ris() & 2, 2);
}
