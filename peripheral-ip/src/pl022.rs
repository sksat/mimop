//! ARM PL022 SSP (PrimeCell Synchronous Serial Port, revision r1p4).
//!
//! Industry-standard SPI/SSP IP used in RP2040 (SPI0/SPI1), RP2350, and
//! many other SoCs. Supports Motorola SPI, TI synchronous serial, and
//! National Microwire frame formats with programmable 4-16 bit data size.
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
}

impl Spi {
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
        if !self.tx_fifo.is_empty() {
            sr |= SR_BSY;
        }
        sr
    }

    /// Read SSPDR, popping from the RX FIFO.
    pub fn read_dr(&mut self) -> u32 {
        self.rx_fifo.pop_front().unwrap_or(0) as u32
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
                self.cr1 = value & CR1_MASK;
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

    /// Write a frame to the TX FIFO. In loopback mode with the SSP enabled,
    /// the frame is immediately looped into the RX FIFO.
    fn write_dr(&mut self, value: u32) -> Option<u16> {
        let frame = (value as u16) & self.frame_mask();
        if self.tx_fifo.len() < FIFO_DEPTH {
            self.tx_fifo.push_back(frame);
            // Loopback: the transmitted frame appears on RX. This models the
            // synchronous transfer completing immediately (timing is handled
            // at the SoC/scheduler layer via `frame_cycles`).
            if self.is_enabled() && self.is_loopback() {
                self.complete_frame();
            }
            Some(frame)
        } else {
            // FIFO full: frame dropped.
            None
        }
    }

    /// Complete one queued frame: move it from TX to RX (loopback / transfer).
    /// Sets the receive-overrun flag if the RX FIFO is full.
    fn complete_frame(&mut self) {
        if let Some(frame) = self.tx_fifo.pop_front() {
            if self.rx_fifo.len() < FIFO_DEPTH {
                self.rx_fifo.push_back(frame);
            } else {
                // RX overrun: incoming data discarded, ROR latched.
                self.ris_latched |= INT_ROR;
            }
        }
    }

    /// Drain all queued TX frames (e.g. to deliver to an external device).
    pub fn drain_tx(&mut self) -> Vec<u16> {
        self.tx_fifo.drain(..).collect()
    }

    /// Inject a frame into the RX FIFO (external device response / replay).
    /// Masks to the current frame width. Latches ROR on overflow.
    pub fn inject_rx(&mut self, frame: u16) {
        let frame = frame & self.frame_mask();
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

impl DreqSource for Spi {
    fn tx_dreq(&self) -> bool {
        self.tx_space_available()
    }

    fn rx_dreq(&self) -> bool {
        self.rx_available()
    }
}

impl essiun_core::state::RestoreState for Spi {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        if self.tx_fifo.len() <= FIFO_DEPTH
            && self.rx_fifo.len() <= FIFO_DEPTH
            && self.cpsr & !CPSR_MASK == 0
            && self.cpsr & 1 == 0
        {
            Ok(())
        } else {
            Err(essiun_core::state::StateError::InvalidState(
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
        assert_eq!(spi.read_dr(), 0x0B);
    }

    #[test]
    fn loopback_roundtrip() {
        let mut spi = Spi::new();
        enable_loopback_8bit(&mut spi);

        // Write three frames; each loops directly to RX.
        for b in [0x12u32, 0x34, 0x56] {
            spi.write(0x08, b);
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
