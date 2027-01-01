//! Synopsys DesignWare APB I2C (DW_apb_i2c, v2.01+).
//!
//! Timed operations use the SoC-owned [network::Network].
//! Register semantics follow RP2040 §4.3.17 and RP2350 §12.2.17.
pub mod network;
mod target;
#[cfg(test)]
mod timed_tests;

use std::collections::VecDeque;

use crate::{DreqSource, InterruptSource, MmioRegisterBlock};

/// TX and RX FIFO depth on RP2040: 16 entries each (DW_apb_i2c IC_*_BUFFER_DEPTH).
const FIFO_DEPTH: usize = 16;

const IC_CON: u32 = 0x00;
const IC_TAR: u32 = 0x04;
const IC_SAR: u32 = 0x08;
/// IC_DATA_CMD: write queues a command/data; read pops the RX FIFO. Side-effect
/// register — the SoC bus path must route reads through [`I2c::read_data_cmd`].
pub const IC_DATA_CMD: u32 = 0x10;
const IC_SS_SCL_HCNT: u32 = 0x14;
const IC_SS_SCL_LCNT: u32 = 0x18;
const IC_FS_SCL_HCNT: u32 = 0x1c;
const IC_FS_SCL_LCNT: u32 = 0x20;
const IC_INTR_STAT: u32 = 0x2c;
const IC_INTR_MASK: u32 = 0x30;
const IC_RAW_INTR_STAT: u32 = 0x34;
const IC_RX_TL: u32 = 0x38;
const IC_TX_TL: u32 = 0x3c;
const IC_CLR_INTR: u32 = 0x40;
const IC_CLR_RX_UNDER: u32 = 0x44;
const IC_CLR_RX_OVER: u32 = 0x48;
const IC_CLR_TX_OVER: u32 = 0x4c;
const IC_CLR_RD_REQ: u32 = 0x50;
const IC_CLR_TX_ABRT: u32 = 0x54;
const IC_CLR_RX_DONE: u32 = 0x58;
const IC_CLR_ACTIVITY: u32 = 0x5c;
const IC_CLR_STOP_DET: u32 = 0x60;
const IC_CLR_START_DET: u32 = 0x64;
const IC_CLR_GEN_CALL: u32 = 0x68;
const IC_ENABLE: u32 = 0x6c;
const IC_STATUS: u32 = 0x70;
const IC_TXFLR: u32 = 0x74;
const IC_RXFLR: u32 = 0x78;
const IC_SDA_HOLD: u32 = 0x7c;
const IC_TX_ABRT_SOURCE: u32 = 0x80;
const IC_DMA_CR: u32 = 0x88;
const IC_SDA_SETUP: u32 = 0x94;
const IC_ACK_GENERAL_CALL: u32 = 0x98;
const IC_ENABLE_STATUS: u32 = 0x9c;
const IC_FS_SPKLEN: u32 = 0xa0;
const IC_COMP_PARAM_1: u32 = 0xf4;
const IC_COMP_VERSION: u32 = 0xf8;
const IC_COMP_TYPE: u32 = 0xfc;

const CON_MASTER_MODE: u32 = 1 << 0; // master enable
const CON_SPEED_SHIFT: u32 = 1; // [2:1] speed (1=std, 2=fast)
const CON_SPEED_MASK: u32 = 0x3 << CON_SPEED_SHIFT;
const CON_IC_RESTART_EN: u32 = 1 << 5;
const CON_IC_SLAVE_DISABLE: u32 = 1 << 6;
/// Writable / readable IC_CON bits (RP2040 reset value is 0x65: MASTER_MODE,
/// SPEED=fast, IC_SLAVE_DISABLE, IC_RESTART_EN).
const CON_MASK: u32 = 0x3FF;
const CON_RESET: u32 =
    CON_MASTER_MODE | (2 << CON_SPEED_SHIFT) | CON_IC_RESTART_EN | CON_IC_SLAVE_DISABLE;

const CMD_DAT_MASK: u32 = 0xFF; // [7:0] data
const CMD_READ: u32 = 1 << 8; // 1 = read, 0 = write
const CMD_STOP: u32 = 1 << 9; // issue STOP after this byte
const CMD_RESTART: u32 = 1 << 10; // issue RESTART before this byte

const ENABLE_EN: u32 = 1 << 0;
// RP2040 §4.3.10.4 and RP2350 §12.2.10.4 keep ABORT asserted through STOP.
const ENABLE_ABORT: u32 = 1 << 1;
const ENABLE_TX_CMD_BLOCK: u32 = 1 << 2;
const ENABLE_MASK: u32 = ENABLE_EN | ENABLE_ABORT | ENABLE_TX_CMD_BLOCK;

const STATUS_ACTIVITY: u32 = 1 << 0; // I2C activity
const STATUS_TFNF: u32 = 1 << 1; // TX FIFO not full
const STATUS_TFE: u32 = 1 << 2; // TX FIFO empty
const STATUS_RFNE: u32 = 1 << 3; // RX FIFO not empty
const STATUS_RFF: u32 = 1 << 4; // RX FIFO full
const STATUS_MST_ACTIVITY: u32 = 1 << 5; // master FSM activity

/// RX FIFO below threshold underflow (read empty RX).
pub const INT_RX_UNDER: u32 = 1 << 0;
/// RX FIFO overflow.
pub const INT_RX_OVER: u32 = 1 << 1;
/// RX FIFO at or above RX_TL threshold.
pub const INT_RX_FULL: u32 = 1 << 2;
/// TX FIFO overflow.
pub const INT_TX_OVER: u32 = 1 << 3;
/// TX FIFO at or below TX_TL threshold.
pub const INT_TX_EMPTY: u32 = 1 << 4;
/// Slave read request (slave mode).
pub const INT_RD_REQ: u32 = 1 << 5;
/// Transmit aborted.
pub const INT_TX_ABRT: u32 = 1 << 6;
/// Slave receive done.
pub const INT_RX_DONE: u32 = 1 << 7;
/// I2C activity.
pub const INT_ACTIVITY: u32 = 1 << 8;
/// STOP condition detected.
pub const INT_STOP_DET: u32 = 1 << 9;
/// START condition detected.
pub const INT_START_DET: u32 = 1 << 10;
/// General call received.
pub const INT_GEN_CALL: u32 = 1 << 11;
pub const INT_RESTART_DET: u32 = 1 << 12;
const INT_ALL_MASK: u32 = 0x1fff;
pub const IC_CLR_RESTART_DET: u32 = 0xa8;
const IC_SLV_DATA_NACK_ONLY: u32 = 0x84;
const IC_DMA_TDLR: u32 = 0x8c;
const IC_DMA_RDLR: u32 = 0x90;
const STATUS_SLV_ACTIVITY: u32 = 1 << 6;
const CON_STOP_DET_IFADDRESSED: u32 = 1 << 7;
const CON_TX_EMPTY_CTRL: u32 = 1 << 8;
const CON_RX_FIFO_FULL_HLD_CTRL: u32 = 1 << 9;
const CON_10BIT_MASTER: u32 = 1 << 4;
const CON_10BIT_SLAVE: u32 = 1 << 3;
const TAR_SPECIAL: u32 = 1 << 11;
const TAR_GC_OR_START: u32 = 1 << 10;
const ABRT_SLVFLUSH_TXFIFO: u32 = 1 << 13;
const ABRT_SLVRD_INTX: u32 = 1 << 15;
const ARB_LOST: u32 = 1 << 12;
const ABRT_SLV_ARBLOST: u32 = 1 << 14;
const ABRT_10ADDR1_NOACK: u32 = 2;
const ABRT_10ADDR2_NOACK: u32 = 4;
const ABRT_GCALL_NOACK: u32 = 1 << 4;
const ABRT_GCALL_READ: u32 = 1 << 5;
const ABRT_SBYTE_ACKDET: u32 = 1 << 7;
const ABRT_SBYTE_NORSTRT: u32 = 1 << 9;
const ABRT_10B_RD_NORSTRT: u32 = 1 << 10;
const ABRT_7B_ADDR_NOACK: u32 = 1;
const ABRT_TXDATA_NOACK: u32 = 1 << 3;
const TX_FLUSH_SHIFT: u32 = 23;

/// ABRT_USER_ABRT (bit 16): master aborted by software writing IC_ENABLE.ABORT.
pub const ABRT_USER_ABRT: u32 = 1 << 16;

const INTR_MASK_RESET: u32 = 0x8FF;

const DMA_RDMAE: u32 = 1 << 0; // receive DMA enable
const DMA_TDMAE: u32 = 1 << 1; // transmit DMA enable
const DMA_MASK: u32 = 0x3;

// IC_COMP_PARAM_1: parameter register. The generic Synopsys DW_apb_i2c IP
// resets this to 0x0000_0002, but the RP2040 SVD documents this register as
// "unimplemented" and it reads as 0 on real silicon. Earlier revisions of this
// model used a synthesized 0x0044_0042 and were then "corrected" to the
// upstream IP default 0x0000_0002; both are wrong for RP2040. Return 0 to
// match the SVD/silicon and avoid misleading software that probes this
// register for FIFO depth or IP capabilities.
const COMP_PARAM_1: u32 = 0;
const COMP_VERSION: u32 = 0x3230_312A; // "2.01*"
const COMP_TYPE: u32 = 0x4457_0140; // "DW" + 0x0140

/// A pending read request queued via IC_DATA_CMD with CMD=read. The model
/// resolves it against an injectable response source (see [`I2c::service_read`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReadRequest {
    /// Issue a RESTART before this read.
    pub restart: bool,
    /// Issue a STOP after this read.
    pub stop: bool,
}

/// A queued TX byte (write command) carrying its STOP/RESTART flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TxByte {
    /// Data byte to transmit.
    pub data: u8,
    /// Issue a RESTART before this byte.
    pub restart: bool,
    /// Issue a STOP after this byte.
    pub stop: bool,
}

/// A single IC_DATA_CMD entry in the (ordered) TX command FIFO. DW_apb_i2c has
/// one hardware TX FIFO that mixes write and read commands; preserving their
/// program order is required so that combined transfers (e.g. write register
/// address, repeated-start read) reach the component in the correct order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Cmd {
    /// Write command: transmit `data` with the given STOP/RESTART flags.
    Write(TxByte),
    /// Read command: pull one byte into the RX FIFO when serviced.
    Read(ReadRequest),
}

/// Synopsys DW_apb_i2c register-level model.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct I2c {
    /// Ordered TX command FIFO: a single hardware FIFO mixing write and read
    /// commands. Program order is preserved so combined transactions (write
    /// register address -> repeated-start read) reach the component and
    /// scheduler in the order the firmware issued them.
    tx_fifo: VecDeque<Cmd>,
    rx_fifo: VecDeque<u8>,
    con: u32,
    tar: u32,
    sar: u32,
    enable: u32,
    intr_mask: u32,
    rx_tl: u32,
    tx_tl: u32,
    dma_cr: u32,
    dma_tx: u32,
    dma_rx: u32,
    nack: bool,
    ack_general: bool,
    sda_hold: u32,
    sda_setup: u32,
    spklen: u32,
    ss_scl_hcnt: u32,
    ss_scl_lcnt: u32,
    fs_scl_hcnt: u32,
    fs_scl_lcnt: u32,
    /// Latched raw interrupt status (software-clearable sources). FIFO-level
    /// sources (RX_FULL / TX_EMPTY) are dynamic and computed on read.
    raw_latched: u32,
    /// IC_TX_ABRT_SOURCE latch (cleared by reading IC_CLR_TX_ABRT).
    tx_abrt_source: u32,
    activity: bool,
    /// The head of `tx_fifo` is in the shift register and no longer counts as queued.
    shifting: bool,
}

impl Default for I2c {
    fn default() -> Self {
        Self {
            tx_fifo: VecDeque::new(),
            rx_fifo: VecDeque::new(),
            con: CON_RESET,
            tar: 0x55,
            sar: 0x055, // DW_apb_i2c reset for IC_SAR
            enable: 0,
            intr_mask: INTR_MASK_RESET,
            // RP2040 reset: RX_TL=0 (1 entry), TX_TL=0.
            rx_tl: 0,
            tx_tl: 0,
            dma_cr: 0,
            dma_tx: 0,
            dma_rx: 0,
            nack: false,
            ack_general: true,
            sda_hold: 1,
            sda_setup: 0x64,
            spklen: 7,
            // DW_apb_i2c reset SCL counts (RP2040 reset values).
            ss_scl_hcnt: 0x0028,
            ss_scl_lcnt: 0x002f,
            fs_scl_hcnt: 0x0006,
            fs_scl_lcnt: 0x000d,
            raw_latched: 0,
            tx_abrt_source: 0,
            activity: false,
            shifting: false,
        }
    }
}

impl I2c {
    fn abort_fifo(&mut self, source: u32) {
        self.set_tx_abort(source | ((self.tx_level() as u32) << TX_FLUSH_SHIFT))
    }
    fn start_byte(&self) -> bool {
        self.tar & (TAR_SPECIAL | TAR_GC_OR_START) == (TAR_SPECIAL | TAR_GC_OR_START)
    }
    fn general(&self) -> bool {
        self.tar & (TAR_SPECIAL | TAR_GC_OR_START) == TAR_SPECIAL
    }
    fn clear_abort_source(&mut self) {
        self.tx_abrt_source &= if self.start_byte() && !self.restart_enabled() {
            ABRT_SBYTE_NORSTRT
        } else {
            0
        };
    }
    pub fn tx_request(&self) -> bool {
        self.is_enabled()
            && self.tx_dma_enabled()
            && self.tx_level() <= self.dma_tx as usize
            && self.raw_latched & INT_TX_ABRT == 0
    }
    pub fn rx_request(&self) -> bool {
        self.is_enabled() && self.rx_dma_enabled() && self.rx_level() > self.dma_rx as usize
    }
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the block is enabled (IC_ENABLE.ENABLE).
    pub fn is_enabled(&self) -> bool {
        self.enable & ENABLE_EN != 0
    }

    /// Whether configured as master (IC_CON.MASTER_MODE).
    pub fn is_master(&self) -> bool {
        self.con & CON_MASTER_MODE != 0
    }

    /// Speed selection (IC_CON.SPEED): 1 = standard, 2 = fast, 3 = high.
    pub fn speed(&self) -> u32 {
        (self.con & CON_SPEED_MASK) >> CON_SPEED_SHIFT
    }

    /// Whether RESTART generation is enabled (IC_CON.IC_RESTART_EN).
    pub fn restart_enabled(&self) -> bool {
        self.con & CON_IC_RESTART_EN != 0
    }

    /// Target address (IC_TAR, 7- or 10-bit).
    pub fn target_address(&self) -> u32 {
        self.tar & 0x3FF
    }

    /// Slave address (IC_SAR).
    pub fn slave_address(&self) -> u32 {
        self.sar & 0x3FF
    }

    /// Number of entries occupying the TX FIFO (write + read commands both
    /// consume a TX FIFO slot in real hardware).
    pub fn tx_level(&self) -> usize {
        self.tx_fifo.len() - usize::from(self.shifting)
    }
    fn finish_cmd(&mut self) -> Option<Cmd> {
        self.shifting = false;
        self.tx_fifo.pop_front()
    }

    /// Number of entries in the RX FIFO.
    pub fn rx_level(&self) -> usize {
        self.rx_fifo.len()
    }

    /// TX FIFO has space available.
    pub fn tx_space_available(&self) -> bool {
        self.tx_level() < FIFO_DEPTH
    }

    /// RX FIFO has data available.
    pub fn rx_available(&self) -> bool {
        !self.rx_fifo.is_empty()
    }

    /// Whether TX DMA is enabled (IC_DMA_CR.TDMAE).
    pub fn tx_dma_enabled(&self) -> bool {
        self.dma_cr & DMA_TDMAE != 0
    }

    /// Whether RX DMA is enabled (IC_DMA_CR.RDMAE).
    pub fn rx_dma_enabled(&self) -> bool {
        self.dma_cr & DMA_RDMAE != 0
    }

    /// Dynamic raw interrupt status: FIFO-level sources (RX_FULL / TX_EMPTY)
    /// follow the FIFO occupancy; the rest are latched in `raw_latched`.
    fn dynamic_raw(&self) -> u32 {
        let mut raw = self.raw_latched;
        // The dynamic FIFO-level interrupts (RX_FULL / TX_EMPTY) are only
        // generated while the block is enabled. When IC_ENABLE.ENABLE=0 the
        // FIFOs are flushed and the master FSM is idle, so an unused/disabled
        // I2C block must not raise a spurious TX_EMPTY (or RX_FULL) interrupt
        // (DW_apb_i2c: these statuses track the active FIFO controller).
        if self.is_enabled() {
            // RX_FULL: RX FIFO level > RX_TL (DW_apb_i2c: asserts when level
            // exceeds the threshold, i.e. >= RX_TL + 1).
            if self.rx_fifo.len() > self.rx_tl as usize {
                raw |= INT_RX_FULL;
            } else {
                raw &= !INT_RX_FULL;
            }
            // TX_EMPTY: TX FIFO level <= TX_TL.
            let shifting = self.shifting && self.con & CON_TX_EMPTY_CTRL != 0;
            if self.tx_level() <= self.tx_tl as usize && !shifting {
                raw |= INT_TX_EMPTY;
            } else {
                raw &= !INT_TX_EMPTY;
            }
        } else {
            raw &= !(INT_RX_FULL | INT_TX_EMPTY);
        }
        raw & INT_ALL_MASK
    }

    /// IC_RAW_INTR_STAT.
    pub fn raw_intr_stat(&self) -> u32 {
        self.dynamic_raw()
    }

    /// IC_INTR_STAT (masked: raw & mask).
    pub fn intr_stat(&self) -> u32 {
        self.dynamic_raw() & self.intr_mask
    }

    /// Whether an interrupt source can drive the I2C line. Enabled FIFO
    /// sources are dynamic; latched sources survive IC_ENABLE being cleared.
    /// This hint must include every state where `intr_stat()` can be nonzero.
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.intr_mask != 0 && (self.is_enabled() || self.raw_latched != 0)
    }

    /// Whether any masked interrupt is pending.
    #[inline]
    pub fn has_pending_interrupt(&self) -> bool {
        // The mask resets to nonzero, so an unused controller is told apart
        // by its enable bit.
        self.has_irq_enabled() && self.intr_stat() != 0
    }

    /// Compute IC_STATUS.
    fn status(&self) -> u32 {
        let mut s = 0u32;
        if self.activity {
            s |= STATUS_ACTIVITY;
        }
        if self.tx_level() < FIFO_DEPTH {
            s |= STATUS_TFNF;
        }
        if self.tx_level() == 0 {
            s |= STATUS_TFE;
        }
        if !self.rx_fifo.is_empty() {
            s |= STATUS_RFNE;
        }
        if self.rx_fifo.len() >= FIFO_DEPTH {
            s |= STATUS_RFF;
        }
        // Master FSM active while there is outstanding work to transmit.
        if self.activity {
            s |= if self.is_master() {
                STATUS_MST_ACTIVITY
            } else {
                STATUS_SLV_ACTIVITY
            };
        }
        s
    }

    /// Read a register, non-destructively. IC_DATA_CMD peeks the RX FIFO front;
    /// use [`I2c::read_data_cmd`] for the destructive pop. IC_CLR_* reads are
    /// modeled as non-destructive here (peek); the SoC bus path routes the
    /// clearing read through [`I2c::read_clear`].
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            IC_CON => self.con,
            IC_ACK_GENERAL_CALL => self.ack_general.into(),
            IC_TAR => self.tar,
            IC_SAR => self.sar,
            IC_DATA_CMD => self.rx_fifo.front().copied().unwrap_or(0) as u32,
            IC_SS_SCL_HCNT => self.ss_scl_hcnt,
            IC_SS_SCL_LCNT => self.ss_scl_lcnt,
            IC_FS_SCL_HCNT => self.fs_scl_hcnt,
            IC_FS_SCL_LCNT => self.fs_scl_lcnt,
            IC_INTR_STAT => self.intr_stat(),
            IC_INTR_MASK => self.intr_mask,
            IC_RAW_INTR_STAT => self.raw_intr_stat(),
            IC_RX_TL => self.rx_tl,
            IC_TX_TL => self.tx_tl,
            // Clear-on-read registers peek as their cleared sources (0 here).
            IC_CLR_INTR | IC_CLR_RX_UNDER | IC_CLR_RX_OVER | IC_CLR_TX_OVER | IC_CLR_RD_REQ
            | IC_CLR_RX_DONE | IC_CLR_ACTIVITY | IC_CLR_STOP_DET | IC_CLR_START_DET
            | IC_CLR_GEN_CALL => 0,
            IC_CLR_TX_ABRT => 0,
            IC_ENABLE => self.enable & ENABLE_MASK,
            IC_STATUS => self.status(),
            IC_TXFLR => self.tx_level() as u32,
            IC_RXFLR => self.rx_fifo.len() as u32,
            IC_SDA_HOLD => self.sda_hold,
            IC_SDA_SETUP => self.sda_setup,
            IC_FS_SPKLEN => self.spklen,
            IC_TX_ABRT_SOURCE => self.tx_abrt_source,
            IC_DMA_TDLR => self.dma_tx,
            IC_DMA_RDLR => self.dma_rx,
            IC_SLV_DATA_NACK_ONLY => self.nack as u32,
            IC_DMA_CR => self.dma_cr,
            IC_ENABLE_STATUS => self.enable & ENABLE_EN,
            IC_COMP_PARAM_1 => COMP_PARAM_1,
            IC_COMP_VERSION => COMP_VERSION,
            IC_COMP_TYPE => COMP_TYPE,
            _ => 0,
        }
    }

    /// Read IC_DATA_CMD, popping the RX FIFO. Latches RX_UNDER on underflow.
    pub fn read_data_cmd(&mut self) -> u32 {
        match self.rx_fifo.pop_front() {
            Some(b) => b as u32,
            None => {
                self.raw_latched |= INT_RX_UNDER;
                0
            }
        }
    }

    /// Read a clear-on-read interrupt register, clearing the corresponding
    /// latched source(s). DW_apb_i2c specifies that IC_CLR_* reads return the
    /// PRE-clear value of the corresponding source bit (1 if it was asserted,
    /// 0 otherwise). The SoC bus path routes IC_CLR_* reads here.
    pub fn read_clear(&mut self, offset: u32) -> u32 {
        // Helper: compute current raw before any clearing side-effect.
        let raw = self.dynamic_raw();
        match offset {
            IC_CLR_INTR => {
                // Clear all software-clearable sources (everything except the
                // dynamic FIFO-level RX_FULL / TX_EMPTY, which are not latched).
                self.raw_latched = 0;
                self.clear_abort_source();
                // IC_CLR_INTR reads as 0 per DW_apb_i2c spec (it has no value
                // field; the read merely triggers the clear-all side effect).
                0
            }
            IC_CLR_RX_UNDER => {
                let pre = raw & INT_RX_UNDER;
                self.raw_latched &= !INT_RX_UNDER;
                pre
            }
            IC_CLR_RX_OVER => {
                let pre = (raw & INT_RX_OVER) >> 1;
                self.raw_latched &= !INT_RX_OVER;
                pre
            }
            IC_CLR_TX_OVER => {
                let pre = (raw & INT_TX_OVER) >> 3;
                self.raw_latched &= !INT_TX_OVER;
                pre
            }
            IC_CLR_RESTART_DET => {
                self.raw_latched &= !INT_RESTART_DET;
                (raw & INT_RESTART_DET) >> 12
            }
            IC_CLR_RD_REQ => {
                let pre = (raw & INT_RD_REQ) >> 5;
                self.raw_latched &= !INT_RD_REQ;
                pre
            }
            IC_CLR_TX_ABRT => {
                let pre = (raw & INT_TX_ABRT) >> 6;
                self.raw_latched &= !INT_TX_ABRT;
                self.clear_abort_source();
                pre
            }
            IC_CLR_RX_DONE => {
                let pre = (raw & INT_RX_DONE) >> 7;
                self.raw_latched &= !INT_RX_DONE;
                pre
            }
            IC_CLR_ACTIVITY => {
                let pre = (raw & INT_ACTIVITY) >> 8;
                // ACTIVITY clears only when the bus is idle.
                if !self.activity {
                    self.raw_latched &= !INT_ACTIVITY;
                }
                pre
            }
            IC_CLR_STOP_DET => {
                let pre = (raw & INT_STOP_DET) >> 9;
                self.raw_latched &= !INT_STOP_DET;
                pre
            }
            IC_CLR_START_DET => {
                let pre = (raw & INT_START_DET) >> 10;
                self.raw_latched &= !INT_START_DET;
                pre
            }
            IC_CLR_GEN_CALL => {
                let pre = (raw & INT_GEN_CALL) >> 11;
                self.raw_latched &= !INT_GEN_CALL;
                pre
            }
            // Non-clear offset: fall back to the plain read.
            _ => self.read(offset),
        }
    }

    /// Write a register. IC_DATA_CMD writes queue a command (see
    /// `I2c::write_data_cmd`).
    pub fn write(&mut self, offset: u32, value: u32) {
        match offset {
            IC_CON => {
                // IC_CON is writable only while the block is disabled.
                if !self.is_enabled() {
                    self.con = value & CON_MASK;
                }
            }
            IC_ACK_GENERAL_CALL => self.ack_general = value & 1 != 0,
            IC_TAR => {
                if !self.is_enabled() {
                    self.tar = value & 0xfff;
                }
            }
            IC_SAR => {
                if !self.is_enabled() {
                    self.sar = value & 0x3FF;
                }
            }
            IC_DATA_CMD => {
                self.write_data_cmd(value);
            }
            // The timing registers keep their value while the block is enabled, and the
            // hardware raises too small a count to the minimum (RP2040 §4.3.17). The
            // minimum of IC_SDA_SETUP is a rule for software: the datasheet names no limit
            // in the hardware.
            IC_SS_SCL_HCNT | IC_SS_SCL_LCNT | IC_FS_SCL_HCNT | IC_FS_SCL_LCNT | IC_SDA_HOLD
            | IC_SDA_SETUP | IC_FS_SPKLEN
                if self.is_enabled() => {}
            IC_SS_SCL_HCNT => self.ss_scl_hcnt = (value & 0xFFFF).max(6),
            IC_SS_SCL_LCNT => self.ss_scl_lcnt = (value & 0xFFFF).max(8),
            IC_FS_SCL_HCNT => self.fs_scl_hcnt = (value & 0xFFFF).max(6),
            IC_FS_SCL_LCNT => self.fs_scl_lcnt = (value & 0xFFFF).max(8),
            IC_SDA_SETUP => self.sda_setup = value & 0xFF,
            IC_FS_SPKLEN => self.spklen = (value & 0xFF).max(1),
            IC_INTR_MASK => self.intr_mask = value & INT_ALL_MASK,
            IC_RX_TL => self.rx_tl = value & 0xFF,
            IC_TX_TL => self.tx_tl = value & 0xFF,
            IC_DMA_TDLR => self.dma_tx = value & 15,
            IC_DMA_RDLR => self.dma_rx = value & 15,
            IC_SLV_DATA_NACK_ONLY if !self.is_enabled() => self.nack = value & 1 != 0,
            IC_ENABLE => {
                let abort = if self.is_enabled() && self.is_master() {
                    (self.enable | value) & ENABLE_ABORT
                } else {
                    0
                };
                let block = if self.is_master() && (self.activity || self.tx_level() != 0) {
                    self.enable & value & ENABLE_TX_CMD_BLOCK
                } else {
                    value & ENABLE_TX_CMD_BLOCK
                };
                self.enable = (value & ENABLE_EN) | block | abort;
                if !self.is_enabled() {
                    self.tx_fifo.clear();
                    self.shifting = false;
                    self.rx_fifo.clear();
                    self.activity = false;
                    self.tx_abrt_source = 0;
                    self.raw_latched &= !INT_ACTIVITY;
                }
            }
            IC_SDA_HOLD => self.sda_hold = value & 0x00FF_FFFF,
            IC_DMA_CR => self.dma_cr = value & DMA_MASK,
            // Read-only / clear-on-read registers ignore writes.
            _ => {}
        }
    }

    /// Queue an IC_DATA_CMD entry. A write command pushes a [`TxByte`]; a read
    /// command pushes a read request. Both occupy a TX FIFO slot; overflow
    /// latches TX_OVER.
    fn write_data_cmd(&mut self, value: u32) {
        // Writes to IC_DATA_CMD only take effect when enabled.
        if !self.is_enabled() || self.raw_latched & INT_TX_ABRT != 0 {
            return;
        }
        if self.tx_level() >= FIFO_DEPTH {
            self.raw_latched |= INT_TX_OVER;
            return;
        }
        if self.is_master() {
            self.activity = self.enable & ENABLE_TX_CMD_BLOCK == 0
        } else if value & CMD_READ != 0 {
            self.abort_fifo(ABRT_SLVRD_INTX);
            return;
        }
        let restart = value & CMD_RESTART != 0;
        let stop = value & CMD_STOP != 0;
        // Push onto the single ordered command FIFO so write/read program order
        // is preserved (a read never overtakes a preceding write).
        if value & CMD_READ != 0 {
            self.tx_fifo
                .push_back(Cmd::Read(ReadRequest { restart, stop }));
        } else {
            self.tx_fifo.push_back(Cmd::Write(TxByte {
                data: (value & CMD_DAT_MASK) as u8,
                restart,
                stop,
            }));
        }
    }

    /// SCL period in cycles of the I2C clock.
    fn scl_period(&self) -> u32 {
        let (high, low) = self.scl_times();
        high + low
    }
    /// High and low time of SCL (RP2040 §4.3.14.1).
    fn scl_times(&self) -> (u32, u32) {
        let (hcnt, lcnt) = match self.speed() {
            1 => (self.ss_scl_hcnt, self.ss_scl_lcnt),
            _ => (self.fs_scl_hcnt, self.fs_scl_lcnt),
        };
        (hcnt + self.spklen + 7, lcnt + 1)
    }

    /// Peek the command at the head of the ordered TX FIFO without consuming it.
    pub fn peek_cmd(&self) -> Option<Cmd> {
        self.tx_fifo.front().copied()
    }

    /// Drain the leading run of write (TX) commands, delivering them to an
    /// external component in order. Draining stops at the first read command
    /// so that a read never overtakes a write that the firmware queued after it
    /// (single ordered hardware TX FIFO). A pending read at the head must be
    /// resolved via [`I2c::service_read`] before the writes behind it become
    /// drainable.
    pub fn drain_tx(&mut self) -> Vec<TxByte> {
        let mut out = Vec::new();
        while let Some(Cmd::Write(_)) = self.tx_fifo.front() {
            if let Some(Cmd::Write(b)) = self.finish_cmd() {
                out.push(b);
            }
        }
        if self.tx_fifo.is_empty() {
            self.activity = false;
        }
        out
    }

    /// Service the read command at the head of the ordered TX FIFO by supplying
    /// a response byte from a component: pops the head read and pushes `byte`
    /// into the RX FIFO. Returns `true` if a read was serviced. Returns `false`
    /// if the queue is empty or its head is still a write command (which must be
    /// drained first to preserve order). Latches RX_OVER on RX overflow.
    pub fn service_read(&mut self, byte: u8) -> bool {
        if !matches!(self.tx_fifo.front(), Some(Cmd::Read(_))) {
            return false;
        }
        self.finish_cmd();
        if self.rx_fifo.len() < FIFO_DEPTH {
            self.rx_fifo.push_back(byte);
        } else {
            self.raw_latched |= INT_RX_OVER;
        }
        true
    }

    /// Number of outstanding (unserviced) read commands anywhere in the TX FIFO.
    pub fn pending_reads(&self) -> usize {
        self.tx_fifo
            .iter()
            .filter(|c| matches!(c, Cmd::Read(_)))
            .count()
    }

    /// Inject a byte directly into the RX FIFO (replay / component response).
    /// Latches RX_OVER on overflow.
    pub fn inject_rx(&mut self, byte: u8) {
        if self.rx_fifo.len() < FIFO_DEPTH {
            self.rx_fifo.push_back(byte);
        } else {
            self.raw_latched |= INT_RX_OVER;
        }
    }

    /// Latch a transmit-abort with the given IC_TX_ABRT_SOURCE bits.
    /// Received bytes are lost too: RP2040 §4.3.17, IC_RAW_INTR_STAT.TX_ABRT
    /// empties both FIFOs.
    pub fn set_tx_abort(&mut self, source: u32) {
        self.rx_fifo.clear();
        self.tx_abrt_source = source;
        self.raw_latched |= INT_TX_ABRT;
        self.tx_fifo.clear();
        self.shifting = false;
    }

    /// Latch STOP_DET (transfer completed). Used by the SoC scheduler when a
    /// command sequence with a STOP flag finishes.
    pub fn set_stop_det(&mut self) {
        self.raw_latched |= INT_STOP_DET;
    }
}

impl MmioRegisterBlock for I2c {
    fn read_reg(&self, offset: u32) -> u32 {
        self.read(offset)
    }

    fn write_reg(&mut self, offset: u32, value: u32) {
        self.write(offset, value);
    }
}

impl InterruptSource for I2c {
    fn pending_irq_bits(&self) -> u32 {
        self.intr_stat()
    }
}

impl DreqSource for I2c {
    fn tx_dreq(&self) -> bool {
        self.tx_request()
    }

    fn rx_dreq(&self) -> bool {
        self.rx_request()
    }
}

impl mimop::state::RestoreState for I2c {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        let queued = self.tx_fifo.len().checked_sub(self.shifting.into());
        if queued.is_some_and(|n| n <= FIFO_DEPTH) && self.rx_fifo.len() <= FIFO_DEPTH {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "I2c FIFO or register state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enable an I2C block in master mode (it comes up master by reset).
    fn enable(i2c: &mut I2c) {
        i2c.write(IC_ENABLE, ENABLE_EN);
    }

    #[test]
    fn reset_state() {
        let i2c = I2c::new();
        assert!(!i2c.is_enabled());
        assert!(i2c.is_master(), "reset value selects master mode");
        assert_eq!(i2c.speed(), 2, "reset selects fast mode");
        assert!(i2c.restart_enabled());
        // Empty FIFOs: TFE+TFNF set, RFNE/RFF clear.
        let s = i2c.read(IC_STATUS);
        assert!(s & STATUS_TFE != 0, "TFE set when TX empty");
        assert!(s & STATUS_TFNF != 0, "TFNF set when not full");
        assert!(s & STATUS_RFNE == 0, "RFNE clear when RX empty");
        assert!(s & STATUS_RFF == 0, "RFF clear when RX empty");
    }

    #[test]
    fn con_writable_only_when_disabled() {
        let mut i2c = I2c::new();
        // Disabled: writes take effect.
        i2c.write(IC_CON, CON_MASTER_MODE | (1 << CON_SPEED_SHIFT));
        assert_eq!(i2c.speed(), 1);
        // Enable, then attempt to change CON -> ignored.
        enable(&mut i2c);
        i2c.write(IC_CON, CON_MASTER_MODE | (2 << CON_SPEED_SHIFT));
        assert_eq!(i2c.speed(), 1, "IC_CON is read-only while enabled");
    }

    #[test]
    fn data_cmd_ignored_while_disabled() {
        let mut i2c = I2c::new();
        // No enable -> write command dropped.
        i2c.write(IC_DATA_CMD, 0x42);
        assert_eq!(i2c.tx_level(), 0, "DATA_CMD ignored while disabled");
    }

    #[test]
    fn write_command_queues_tx_fifo() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.write(IC_DATA_CMD, 0x55);
        i2c.write(IC_DATA_CMD, 0xAA);
        assert_eq!(i2c.tx_level(), 2);
        assert_eq!(i2c.read(IC_TXFLR), 2);
        let bytes = i2c.drain_tx();
        assert_eq!(bytes.len(), 2);
        assert_eq!(bytes[0].data, 0x55);
        assert_eq!(bytes[1].data, 0xAA);
        assert!(!bytes[0].stop);
    }

    #[test]
    fn write_command_stop_restart_flags() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.write(IC_DATA_CMD, 0x10 | CMD_RESTART);
        i2c.write(IC_DATA_CMD, 0x20 | CMD_STOP);
        let bytes = i2c.drain_tx();
        assert!(bytes[0].restart && !bytes[0].stop);
        assert!(bytes[1].stop && !bytes[1].restart);
    }

    #[test]
    fn read_command_then_service_populates_rx() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        // Queue two read requests.
        i2c.write(IC_DATA_CMD, CMD_READ);
        i2c.write(IC_DATA_CMD, CMD_READ | CMD_STOP);
        assert_eq!(i2c.pending_reads(), 2);
        assert_eq!(i2c.tx_level(), 2, "read requests occupy TX FIFO slots");
        // No RX data yet.
        assert!(!i2c.rx_available());

        // Component responds with two bytes.
        assert!(i2c.service_read(0xDE));
        assert!(i2c.service_read(0xAD));
        assert!(!i2c.service_read(0x00), "no more requests to service");

        assert_eq!(i2c.rx_level(), 2);
        assert_eq!(i2c.read(IC_RXFLR), 2);
        // IC_DATA_CMD read pops the RX FIFO in order.
        assert_eq!(i2c.read_data_cmd(), 0xDE);
        assert_eq!(i2c.read_data_cmd(), 0xAD);
        assert!(!i2c.rx_available());
    }

    #[test]
    fn mixed_write_read_preserves_command_order() {
        // Combined register-read sequence: write(addr) -> repeated-start read.
        // The single ordered TX FIFO must deliver the address write to the
        // component BEFORE the read is serviced; a later write must not be
        // returned ahead of the intervening read.
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.write(IC_DATA_CMD, 0xA0); // write register address
        i2c.write(IC_DATA_CMD, CMD_READ | CMD_RESTART); // repeated-start read
        i2c.write(IC_DATA_CMD, 0xB7); // trailing write (must come after the read)
        assert_eq!(i2c.tx_level(), 3, "all three commands occupy one FIFO");
        assert_eq!(i2c.pending_reads(), 1);

        // A read must not overtake the leading write: drain only delivers the
        // address byte, stopping at the read at the head.
        let first = i2c.drain_tx();
        assert_eq!(first.len(), 1, "only the leading write drains");
        assert_eq!(first[0].data, 0xA0, "address write delivered first");

        // The read sits at the head now; servicing it consumes it in order.
        assert!(i2c.peek_cmd().is_some());
        assert!(matches!(i2c.peek_cmd(), Some(Cmd::Read(_))));
        assert!(i2c.service_read(0x42), "head read serviced");
        assert_eq!(i2c.rx_level(), 1);
        assert_eq!(i2c.read_data_cmd(), 0x42);

        // Only after the read is consumed does the trailing write become
        // drainable -- order is preserved.
        let rest = i2c.drain_tx();
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].data, 0xB7, "trailing write delivered last");
        assert_eq!(i2c.tx_level(), 0);
    }

    #[test]
    fn service_read_blocked_while_write_at_head() {
        // A read cannot be serviced while a write precedes it in the FIFO: the
        // write must drain first. This keeps the component from injecting a
        // read response before the preceding write has been delivered.
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.write(IC_DATA_CMD, 0x11); // write at head
        i2c.write(IC_DATA_CMD, CMD_READ); // read behind it
        assert_eq!(i2c.pending_reads(), 1);
        assert!(
            !i2c.service_read(0x99),
            "read must not be serviced before the leading write drains"
        );
        assert_eq!(i2c.rx_level(), 0, "no RX byte injected out of order");
        // Drain the write, then the read becomes serviceable.
        let w = i2c.drain_tx();
        assert_eq!(w[0].data, 0x11);
        assert!(i2c.service_read(0x99));
        assert_eq!(i2c.read_data_cmd(), 0x99);
    }

    #[test]
    fn tx_empty_suppressed_while_disabled() {
        // IC_ENABLE=0: the dynamic TX_EMPTY (and RX_FULL) interrupt must not
        // assert, so an unused I2C block raises no spurious interrupt.
        let mut i2c = I2c::new();
        assert!(!i2c.is_enabled());
        assert_eq!(
            i2c.raw_intr_stat() & INT_TX_EMPTY,
            0,
            "disabled block must not assert TX_EMPTY despite empty FIFO"
        );
        assert!(
            !i2c.has_pending_interrupt(),
            "disabled block has no pending interrupt"
        );
        // Enabling makes TX_EMPTY visible for the empty FIFO.
        enable(&mut i2c);
        assert!(
            i2c.raw_intr_stat() & INT_TX_EMPTY != 0,
            "enabled empty FIFO -> TX_EMPTY"
        );
        // RX_FULL is likewise suppressed while disabled.
        i2c.inject_rx(0x01);
        i2c.write(IC_RX_TL, 0);
        assert!(i2c.raw_intr_stat() & INT_RX_FULL != 0, "enabled -> RX_FULL");
        i2c.write(IC_ENABLE, 0);
        assert_eq!(
            i2c.raw_intr_stat() & INT_RX_FULL,
            0,
            "disabled -> RX_FULL suppressed"
        );
    }

    #[test]
    fn pending_interrupt_matches_intr_stat_across_masks_and_fifo_levels() {
        for enabled in [false, true] {
            for tx_count in [0, 1, FIFO_DEPTH] {
                for rx_count in [0, 1, FIFO_DEPTH] {
                    let mut i2c = I2c::new();
                    if enabled {
                        enable(&mut i2c);
                    }
                    for _ in 0..tx_count {
                        i2c.write(IC_DATA_CMD, 0x42);
                    }
                    for _ in 0..rx_count {
                        i2c.inject_rx(0x42);
                    }
                    for mask in [0, INT_TX_EMPTY, INT_RX_FULL, INT_ALL_MASK] {
                        i2c.write(IC_INTR_MASK, mask);
                        assert_eq!(i2c.has_pending_interrupt(), i2c.intr_stat() != 0);
                    }
                }
            }
        }
    }

    #[test]
    fn data_cmd_read_underflow_latches_rx_under() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        // Reading an empty RX FIFO -> RX_UNDER.
        assert_eq!(i2c.read_data_cmd(), 0);
        assert!(i2c.raw_intr_stat() & INT_RX_UNDER != 0);
    }

    #[test]
    fn status_flags_track_fifo_occupancy() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        for i in 0..FIFO_DEPTH as u32 {
            i2c.write(IC_DATA_CMD, i & 0xFF);
        }
        let s = i2c.read(IC_STATUS);
        assert!(s & STATUS_TFNF == 0, "TFNF clear when TX full");
        assert!(s & STATUS_TFE == 0, "TFE clear when TX full");
        assert!(
            s & STATUS_MST_ACTIVITY != 0,
            "master active with TX pending"
        );
        // Overflow drops the entry and latches TX_OVER.
        i2c.write(IC_DATA_CMD, 0xFF);
        assert_eq!(i2c.tx_level(), FIFO_DEPTH);
        assert!(i2c.raw_intr_stat() & INT_TX_OVER != 0);
    }

    #[test]
    fn rx_full_and_overflow() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        for _ in 0..FIFO_DEPTH {
            i2c.inject_rx(0x01);
        }
        assert!(
            i2c.read(IC_STATUS) & STATUS_RFF != 0,
            "RFF set when RX full"
        );
        assert!(i2c.raw_intr_stat() & INT_RX_OVER == 0, "no overrun yet");
        i2c.inject_rx(0x02);
        assert!(
            i2c.raw_intr_stat() & INT_RX_OVER != 0,
            "RX_OVER on overflow"
        );
    }

    #[test]
    fn rx_full_interrupt_threshold() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        // RX_TL = 3 -> RX_FULL asserts when level > 3 (>= 4).
        i2c.write(IC_RX_TL, 3);
        for _ in 0..3 {
            i2c.inject_rx(0x01);
        }
        assert!(i2c.raw_intr_stat() & INT_RX_FULL == 0, "below threshold");
        i2c.inject_rx(0x01); // level = 4
        assert!(i2c.raw_intr_stat() & INT_RX_FULL != 0, "at/above threshold");
    }

    #[test]
    fn tx_empty_interrupt_threshold() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        // TX_TL = 2 -> TX_EMPTY while level <= 2.
        i2c.write(IC_TX_TL, 2);
        assert!(
            i2c.raw_intr_stat() & INT_TX_EMPTY != 0,
            "empty TX -> TX_EMPTY"
        );
        for _ in 0..3 {
            i2c.write(IC_DATA_CMD, 0x00);
        }
        assert!(
            i2c.raw_intr_stat() & INT_TX_EMPTY == 0,
            "above TX_TL -> TX_EMPTY deasserts"
        );
    }

    #[test]
    fn interrupt_mask_and_intr_stat() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        // Mask everything off.
        i2c.write(IC_INTR_MASK, 0);
        i2c.inject_rx(0x01);
        i2c.write(IC_RX_TL, 0);
        assert!(i2c.raw_intr_stat() & INT_RX_FULL != 0, "raw shows RX_FULL");
        assert_eq!(i2c.intr_stat() & INT_RX_FULL, 0, "masked out of intr_stat");
        // Mask in RX_FULL.
        i2c.write(IC_INTR_MASK, INT_RX_FULL);
        assert!(i2c.intr_stat() & INT_RX_FULL != 0, "masked in -> visible");
        assert!(i2c.has_pending_interrupt());
    }

    #[test]
    fn clr_intr_clears_latched_sources() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        // Latch RX_UNDER and TX_OVER.
        i2c.read_data_cmd(); // RX_UNDER
        for _ in 0..(FIFO_DEPTH + 1) {
            i2c.write(IC_DATA_CMD, 0x00); // overflow -> TX_OVER
        }
        assert!(i2c.raw_intr_stat() & INT_RX_UNDER != 0);
        assert!(i2c.raw_intr_stat() & INT_TX_OVER != 0);
        // Clear-all.
        i2c.read_clear(IC_CLR_INTR);
        assert_eq!(i2c.raw_intr_stat() & INT_RX_UNDER, 0);
        assert_eq!(i2c.raw_intr_stat() & INT_TX_OVER, 0);
    }

    #[test]
    fn clr_individual_source() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.read_data_cmd(); // RX_UNDER
        i2c.set_stop_det();
        assert!(i2c.raw_intr_stat() & INT_RX_UNDER != 0);
        assert!(i2c.raw_intr_stat() & INT_STOP_DET != 0);
        // Clear only RX_UNDER; STOP_DET remains.
        i2c.read_clear(IC_CLR_RX_UNDER);
        assert_eq!(i2c.raw_intr_stat() & INT_RX_UNDER, 0);
        assert!(i2c.raw_intr_stat() & INT_STOP_DET != 0);
        i2c.read_clear(IC_CLR_STOP_DET);
        assert_eq!(i2c.raw_intr_stat() & INT_STOP_DET, 0);
    }

    #[test]
    fn tx_abort_latches_source_and_flushes() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.write(IC_DATA_CMD, 0x10);
        i2c.write(IC_DATA_CMD, 0x20);
        // Abort with source bit 0 (ABRT_7B_ADDR_NOACK).
        i2c.set_tx_abort(1 << 0);
        assert_eq!(i2c.tx_level(), 0, "TX flushed on abort");
        assert!(i2c.raw_intr_stat() & INT_TX_ABRT != 0);
        assert_eq!(i2c.read(IC_TX_ABRT_SOURCE), 1 << 0);
        // Clearing TX_ABRT also clears the source register.
        i2c.read_clear(IC_CLR_TX_ABRT);
        assert_eq!(i2c.raw_intr_stat() & INT_TX_ABRT, 0);
        assert_eq!(i2c.read(IC_TX_ABRT_SOURCE), 0);
    }

    #[test]
    fn enable_disable_flushes_fifos() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.write(IC_DATA_CMD, 0x11);
        i2c.inject_rx(0x22);
        assert_eq!(i2c.tx_level(), 1);
        assert_eq!(i2c.rx_level(), 1);
        // Disable -> FIFOs flushed.
        i2c.write(IC_ENABLE, 0);
        assert!(!i2c.is_enabled());
        assert_eq!(i2c.tx_level(), 0);
        assert_eq!(i2c.rx_level(), 0);
    }

    #[test]
    fn activity_and_clr_activity() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.write(IC_DATA_CMD, 0x33);
        assert!(i2c.read(IC_STATUS) & STATUS_ACTIVITY != 0, "activity set");
        // CLR_ACTIVITY has no effect while TX still pending.
        i2c.read_clear(IC_CLR_ACTIVITY);
        assert!(i2c.read(IC_STATUS) & STATUS_ACTIVITY != 0, "still busy");
        // Drain, then clear works.
        i2c.drain_tx();
        i2c.read_clear(IC_CLR_ACTIVITY);
        assert!(
            i2c.read(IC_STATUS) & STATUS_ACTIVITY == 0,
            "idle -> cleared"
        );
    }

    #[test]
    fn dma_enable_and_dreq() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        assert!(!i2c.tx_dma_enabled());
        assert!(!i2c.rx_dma_enabled());
        // No DREQ without DMA enable, even though TX has space.
        assert!(!i2c.tx_dreq());
        i2c.write(IC_DMA_CR, DMA_TDMAE | DMA_RDMAE);
        assert!(i2c.tx_dma_enabled() && i2c.rx_dma_enabled());
        assert!(i2c.tx_dreq(), "TX space + TDMAE -> DREQ");
        assert!(!i2c.rx_dreq(), "no RX data yet");
        i2c.inject_rx(0x01);
        assert!(i2c.rx_dreq(), "RX data + RDMAE -> DREQ");
    }

    #[test]
    fn scl_count_timing() {
        let mut i2c = I2c::new();
        // Standard speed, HCNT = 0x28, LCNT = 0x2f, SPKLEN = 7.
        i2c.write(IC_CON, CON_MASTER_MODE | (1 << CON_SPEED_SHIFT));
        assert_eq!(i2c.scl_times(), (0x28 + 7 + 7, 0x2f + 1));
        // Values below the minimum are raised.
        i2c.write(IC_FS_SPKLEN, 0);
        i2c.write(IC_SS_SCL_HCNT, 0);
        i2c.write(IC_SS_SCL_LCNT, 0);
        assert_eq!(i2c.read(IC_FS_SPKLEN), 1);
        assert_eq!(i2c.scl_times(), (6 + 1 + 7, 8 + 1));
        enable(&mut i2c);
        for register in [IC_SS_SCL_HCNT, IC_FS_SPKLEN, IC_SDA_SETUP, IC_SDA_HOLD] {
            let old = i2c.read(register);
            i2c.write(register, 99);
            assert_eq!(i2c.read(register), old);
        }
    }

    #[test]
    fn identification_registers() {
        let i2c = I2c::new();
        assert_eq!(i2c.read(IC_COMP_TYPE), COMP_TYPE);
        assert_eq!(i2c.read(IC_COMP_VERSION), COMP_VERSION);
        // RP2040 SVD documents IC_COMP_PARAM_1 as unimplemented (reads as 0)
        // even though the generic Synopsys DW_apb_i2c IP defaults to 0x00000002.
        // Pin 0 here so we don't accidentally return the upstream IP default and
        // mislead software that probes this register on RP2040.
        assert_eq!(
            i2c.read(IC_COMP_PARAM_1),
            0,
            "IC_COMP_PARAM_1 reads as 0 on RP2040 (unimplemented)"
        );
    }

    #[test]
    fn clr_register_returns_pre_clear_value() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        // Force RX_OVER by overflowing the RX FIFO.
        for _ in 0..(FIFO_DEPTH + 1) {
            i2c.inject_rx(0xAA);
        }
        assert!(i2c.raw_intr_stat() & INT_RX_OVER != 0);
        // First IC_CLR_RX_OVER read returns 1 (the pre-clear value) and clears.
        assert_eq!(
            i2c.read_clear(IC_CLR_RX_OVER),
            1,
            "IC_CLR_RX_OVER must return 1 when the source was asserted"
        );
        // Second read returns 0 (already cleared).
        assert_eq!(
            i2c.read_clear(IC_CLR_RX_OVER),
            0,
            "IC_CLR_RX_OVER must return 0 once cleared"
        );

        // Same contract for IC_CLR_STOP_DET.
        i2c.set_stop_det();
        assert_eq!(i2c.read_clear(IC_CLR_STOP_DET), 1);
        assert_eq!(i2c.read_clear(IC_CLR_STOP_DET), 0);

        // And for IC_CLR_TX_ABRT: returns 1 when asserted, plus clears the
        // source register.
        i2c.set_tx_abort(1 << 0);
        assert_eq!(i2c.read_clear(IC_CLR_TX_ABRT), 1);
        assert_eq!(i2c.read_clear(IC_CLR_TX_ABRT), 0);

        // A non-asserted source reads as 0 without side effects.
        assert_eq!(i2c.read_clear(IC_CLR_RD_REQ), 0);
    }

    #[test]
    fn enable_register_preserves_tx_cmd_block() {
        let mut i2c = I2c::new();
        i2c.write(IC_ENABLE, ENABLE_EN);
        assert!(i2c.is_enabled(), "ENABLE bit honored");
        assert_eq!(i2c.read(IC_ENABLE) & ENABLE_EN, ENABLE_EN, "EN read-back");

        // TX_CMD_BLOCK is preserved alongside ENABLE.
        i2c.write(IC_ENABLE, ENABLE_EN | ENABLE_TX_CMD_BLOCK);
        let v = i2c.read(IC_ENABLE);
        assert_eq!(
            v & (ENABLE_EN | ENABLE_TX_CMD_BLOCK),
            ENABLE_EN | ENABLE_TX_CMD_BLOCK,
            "EN | TX_CMD_BLOCK read-back"
        );

        // Upper bits beyond the modeled mask are not retained. (Mask out
        // ABORT from the candidate value because ABORT is self-clearing and
        // would have a side effect rather than being stored.)
        i2c.write(IC_ENABLE, !ENABLE_ABORT);
        assert_eq!(
            i2c.read(IC_ENABLE),
            ENABLE_MASK & !ENABLE_ABORT,
            "only modeled non-self-clearing bits are stored"
        );

        // Clearing ENABLE flushes the TX FIFO (regardless of TX_CMD_BLOCK).
        i2c.write(IC_ENABLE, ENABLE_EN);
        i2c.write(IC_DATA_CMD, 0x55);
        assert_eq!(i2c.tx_level(), 1);
        i2c.write(IC_ENABLE, 0);
        assert!(!i2c.is_enabled(), "EN cleared -> disabled");
        assert_eq!(i2c.tx_level(), 0, "disable flushes TX FIFO");
    }

    #[test]
    fn abort_requires_prior_enable() {
        let mut i = I2c::new();
        i.write(IC_ENABLE, ENABLE_ABORT | ENABLE_EN);
        assert_eq!(i.read(IC_ENABLE), ENABLE_EN);
        assert_eq!(i.read(IC_TX_ABRT_SOURCE), 0);
    }
    #[test]
    fn mmio_trait_roundtrip() {
        let mut i2c = I2c::new();
        i2c.write_reg(IC_ENABLE, ENABLE_EN);
        i2c.write_reg(IC_DATA_CMD, 0x7E);
        assert_eq!(i2c.read_reg(IC_TXFLR), 1);
    }

    #[test]
    fn interrupt_source_trait() {
        let mut i2c = I2c::new();
        enable(&mut i2c);
        i2c.write(IC_RX_TL, 0);
        i2c.write(IC_INTR_MASK, INT_RX_FULL);
        i2c.inject_rx(0x01);
        assert_eq!(i2c.pending_irq_bits() & INT_RX_FULL, INT_RX_FULL);
    }
}

#[cfg(test)]
mod irq_enabled_tests {
    use super::*;
    #[test]
    fn pending_interrupt_always_has_irq_enabled_hint() {
        // Exercise the reset mask and each modeled source while IC_ENABLE=0.
        // Latched bits can outlive disable, including ABRT, STOP and ACTIVITY.
        for bit in 0..12 {
            let source = 1u32 << bit;
            for mask in [0, INTR_MASK_RESET, source, INT_ALL_MASK] {
                let mut i2c = I2c::new();
                i2c.raw_latched = source;
                i2c.write(IC_INTR_MASK, mask);
                assert!(
                    !i2c.has_pending_interrupt() || i2c.has_irq_enabled(),
                    "disabled bit {bit}, mask {mask:#x}"
                );
                i2c.write(IC_ENABLE, ENABLE_EN);
                assert!(
                    !i2c.has_pending_interrupt() || i2c.has_irq_enabled(),
                    "enabled bit {bit}, mask {mask:#x}"
                );
            }
        }
        // Also reach the sticky sources through their public transitions.
        let mut i2c = I2c::new();
        i2c.set_tx_abort(ABRT_USER_ABRT);
        i2c.set_stop_det();
        assert!(!i2c.is_enabled());
        assert_ne!(i2c.intr_stat(), 0);
        assert!(i2c.has_pending_interrupt() && i2c.has_irq_enabled());
    }

    #[test]
    fn disabled_block_cannot_drive_irq_hint() {
        let mut i2c = I2c::new();
        assert!(!i2c.has_irq_enabled());
        i2c.write(IC_ENABLE, 1);
        assert!(i2c.has_irq_enabled());
        i2c.write(IC_INTR_MASK, 0);
        assert!(!i2c.has_irq_enabled());
    }
}
