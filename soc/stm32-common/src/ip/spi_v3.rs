//! STM32H743 SPI (RM0433, SPI chapter). Sync before MMIO, clock
//! changes and at next_event. Pin routing and hardware NSS belong to the SoC.
//! Unlike V1/V2, clearing SPE aborts even the active frame and flushes both
//! FIFOs. Disable clears OVR, UDR and CRCE independently of IFCR.
mod audio;
pub use crate::ip::spi::SpiBus;
use crate::ip::{
    merge,
    spi::{External, crc, engine},
};
pub use audio::AudioPins;
use mimop::components::audio::AudioPort;
use mimop::{
    state::{RestoreState, StateError},
    time::Tick,
};
use serde::{Deserialize, Serialize};

pub mod reg {
    pub const CR1: u32 = 0x0;
    pub const CR2: u32 = 0x4;
    pub const CFG1: u32 = 0x8;
    pub const CFG2: u32 = 0xC;
    pub const IER: u32 = 0x10;
    pub const SR: u32 = 0x14;
    pub const IFCR: u32 = 0x18;
    pub const TXDR: u32 = 0x20;
    pub const RXDR: u32 = 0x30;
    pub const CRCPOLY: u32 = 0x40;
    pub const TXCRC: u32 = 0x44;
    pub const RXCRC: u32 = 0x48;
    pub const UDRDR: u32 = 0x4C;
    pub const I2SCFGR: u32 = 0x50;
}
use reg::*;
pub mod bit {
    pub const CR1_SPE: u32 = 1 << 0;
    pub const CR1_MASRX: u32 = 1 << 8;
    pub const CR1_CSTART: u32 = 1 << 9;
    pub const CR1_CSUSP: u32 = 1 << 10;
    pub const CR1_HDDIR: u32 = 1 << 11;
    pub const CR1_SSI: u32 = 1 << 12;
    pub const CR1_CRC33_17: u32 = 1 << 13;
    pub const CR1_RCRCI: u32 = 1 << 14;
    pub const CR1_TCRCI: u32 = 1 << 15;
    pub const CR1_IOLOCK: u32 = 1 << 16;
    pub const CR2_TSIZE_SHIFT: u32 = 0;
    pub const CR2_TSIZE_MASK: u32 = 0xffff;
    pub const CR2_TSER_SHIFT: u32 = 16;
    pub const CR2_TSER_MASK: u32 = 0xffff0000;
    pub const CFG1_DSIZE_SHIFT: u32 = 0;
    pub const CFG1_DSIZE_MASK: u32 = 0x1f;
    pub const CFG1_FTHLV_SHIFT: u32 = 5;
    pub const CFG1_FTHLV_MASK: u32 = 0x1e0;
    pub const CFG1_UDRCFG_SHIFT: u32 = 9;
    pub const CFG1_UDRCFG_MASK: u32 = 0x600;
    pub const CFG1_UDRDET_SHIFT: u32 = 11;
    pub const CFG1_UDRDET_MASK: u32 = 0x1800;
    pub const CFG1_RXDMAEN: u32 = 1 << 14;
    pub const CFG1_TXDMAEN: u32 = 1 << 15;
    pub const CFG1_CRCSIZE_SHIFT: u32 = 16;
    pub const CFG1_CRCSIZE_MASK: u32 = 0x1f0000;
    pub const CFG1_CRCEN: u32 = 1 << 22;
    pub const CFG1_MBR_SHIFT: u32 = 28;
    pub const CFG1_MBR_MASK: u32 = 0x70000000;
    pub const CFG2_MSSI_SHIFT: u32 = 0;
    pub const CFG2_MSSI_MASK: u32 = 0xf;
    pub const CFG2_MIDI_SHIFT: u32 = 4;
    pub const CFG2_MIDI_MASK: u32 = 0xf0;
    pub const CFG2_IOSWP: u32 = 1 << 15;
    pub const CFG2_COMM_SHIFT: u32 = 17;
    pub const CFG2_COMM_MASK: u32 = 0x60000;
    pub const CFG2_SP_SHIFT: u32 = 19;
    pub const CFG2_SP_MASK: u32 = 0x380000;
    pub const CFG2_MASTER: u32 = 1 << 22;
    pub const CFG2_LSBFRST: u32 = 1 << 23;
    pub const CFG2_CPHA: u32 = 1 << 24;
    pub const CFG2_CPOL: u32 = 1 << 25;
    pub const CFG2_SSM: u32 = 1 << 26;
    pub const CFG2_SSIOP: u32 = 1 << 28;
    pub const CFG2_SSOE: u32 = 1 << 29;
    pub const CFG2_SSOM: u32 = 1 << 30;
    pub const CFG2_AFCNTR: u32 = 1 << 31;
    pub const IER_RXPIE: u32 = 1 << 0;
    pub const IER_TXPIE: u32 = 1 << 1;
    pub const IER_DXPIE: u32 = 1 << 2;
    pub const IER_EOTIE: u32 = 1 << 3;
    pub const IER_TXTFIE: u32 = 1 << 4;
    pub const IER_UDRIE: u32 = 1 << 5;
    pub const IER_OVRIE: u32 = 1 << 6;
    pub const IER_CRCEIE: u32 = 1 << 7;
    pub const IER_TIFREIE: u32 = 1 << 8;
    pub const IER_MODFIE: u32 = 1 << 9;
    pub const IER_TSERFIE: u32 = 1 << 10;
    pub const SR_RXP: u32 = 1 << 0;
    pub const SR_TXP: u32 = 1 << 1;
    pub const SR_DXP: u32 = 1 << 2;
    pub const SR_EOT: u32 = 1 << 3;
    pub const SR_TXTF: u32 = 1 << 4;
    pub const SR_UDR: u32 = 1 << 5;
    pub const SR_OVR: u32 = 1 << 6;
    pub const SR_CRCE: u32 = 1 << 7;
    pub const SR_TIFRE: u32 = 1 << 8;
    pub const SR_MODF: u32 = 1 << 9;
    pub const SR_TSERF: u32 = 1 << 10;
    pub const SR_SUSP: u32 = 1 << 11;
    pub const SR_TXC: u32 = 1 << 12;
    pub const SR_RXPLVL_SHIFT: u32 = 13;
    pub const SR_RXPLVL_MASK: u32 = 0x6000;
    pub const SR_RXWNE: u32 = 1 << 15;
    pub const SR_CTSIZE_SHIFT: u32 = 16;
    pub const SR_CTSIZE_MASK: u32 = 0xffff0000;
    pub const IFCR_EOTC: u32 = 1 << 3;
    pub const IFCR_TXTFC: u32 = 1 << 4;
    pub const IFCR_UDRC: u32 = 1 << 5;
    pub const IFCR_OVRC: u32 = 1 << 6;
    pub const IFCR_CRCEC: u32 = 1 << 7;
    pub const IFCR_TIFREC: u32 = 1 << 8;
    pub const IFCR_MODFC: u32 = 1 << 9;
    pub const IFCR_TSERFC: u32 = 1 << 10;
    pub const IFCR_SUSPC: u32 = 1 << 11;
    pub const I2SCFGR_I2SMOD: u32 = 1 << 0;
    pub const I2SCFGR_I2SCFG_SHIFT: u32 = 1;
    pub const I2SCFGR_I2SCFG_MASK: u32 = 0xe;
    pub const I2SCFGR_I2SSTD_SHIFT: u32 = 4;
    pub const I2SCFGR_I2SSTD_MASK: u32 = 0x30;
    pub const I2SCFGR_PCMSYNC: u32 = 1 << 7;
    pub const I2SCFGR_DATLEN_SHIFT: u32 = 8;
    pub const I2SCFGR_DATLEN_MASK: u32 = 0x300;
    pub const I2SCFGR_CHLEN: u32 = 1 << 10;
    pub const I2SCFGR_CKPOL: u32 = 1 << 11;
    pub const I2SCFGR_FIXCH: u32 = 1 << 12;
    pub const I2SCFGR_WSINV: u32 = 1 << 13;
    pub const I2SCFGR_DATFMT: u32 = 1 << 14;
    pub const I2SCFGR_I2SDIV_SHIFT: u32 = 16;
    pub const I2SCFGR_I2SDIV_MASK: u32 = 0xff0000;
    pub const I2SCFGR_ODD: u32 = 1 << 24;
    pub const I2SCFGR_MCKOE: u32 = 1 << 25;
}
use bit::*;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SpiV3Capabilities {
    pub fifo_bytes: usize,
    pub max_bits: u8,
    pub i2s: bool,
}
impl SpiV3Capabilities {
    /// DS12110 SPI1..3. The SVD shares SPI1's fields across all six instances.
    pub const FULL: Self = Self {
        fifo_bytes: 16,
        max_bits: 32,
        i2s: true,
    };
    /// DS12110 SPI4..6.
    pub const BASIC: Self = Self {
        fifo_bytes: 8,
        max_bits: 16,
        i2s: false,
    };
}
pub trait SpiV3Instance: Copy {
    fn capabilities(self) -> SpiV3Capabilities;
}
impl SpiV3Instance for SpiV3Capabilities {
    fn capabilities(self) -> SpiV3Capabilities {
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Frame {
    end: Tick,
    word: u32,
    edges: Option<MasterShift>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum MasterWait {
    Ready,
    Software,
    BeforePulse,
    Inactive,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum SelectPhase {
    Data,
    BeforePulse,
    Inactive,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MasterShift {
    select: SelectPhase,
    count: u8,
    received: u32,
    num: u64,
    den: u64,
    rounding: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SlaveShift {
    release: Option<Tick>,
    armed: bool,
    selected: bool,
    clock: bool,
    samples: u8,
    input: u32,
    output: Option<u32>,
    drive: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpiV3<I = SpiV3Capabilities> {
    id: I,
    cr1: u32,
    cr2: u32,
    cfg1: u32,
    cfg2: u32,
    ier: u32,
    crc_poly: u32,
    tx_crc: u32,
    rx_crc: u32,
    pub external: Option<Box<External>>,
    last_rx: u32,
    last_tx: u32,
    crc_phase: bool,
    wait: MasterWait,
    underrun_tail: bool,
    udrdr: u32,
    i2scfgr: u32,
    audio: Option<Box<audio::Audio>>,
    port: Option<Box<AudioPort>>,
    flags: u32,
    remaining: u16,
    tx: engine::ByteFifo,
    rx: engine::ByteFifo,
    active: Option<Frame>,
    slave: SlaveShift,
    clock_enabled: bool,
    gated_at: Option<Tick>,
    num: u64,
    den: u64,
    // Exact previous (or scheduled) end = end - rounding / den.
    end: Option<Tick>,
    rounding: u64,
}
impl<I: SpiV3Instance> SpiBus for SpiV3<I> {
    fn exchange(&mut self, word: u16, bits: u8) -> u16 {
        self.slave_frame(word.into(), bits).unwrap_or(0) as u16
    }
    fn exchange_wide(&mut self, word: u32, bits: u8) -> u32 {
        self.slave_frame(word, bits).unwrap_or(0)
    }
}
impl<I: SpiV3Instance> SpiV3<I> {
    pub fn new(id: I) -> Self {
        Self {
            id,
            cr1: 0,
            cr2: 0,
            cfg1: 0x0007_0007,
            cfg2: 0,
            ier: 0,
            crc_poly: 0x107,
            tx_crc: 0,
            rx_crc: 0,
            external: None,
            last_rx: 0,
            last_tx: 0,
            crc_phase: false,
            wait: MasterWait::Ready,
            underrun_tail: false,
            udrdr: 0,
            i2scfgr: 0,
            audio: None,
            port: None,
            flags: 0,
            remaining: 0,
            tx: engine::ByteFifo::default(),
            rx: engine::ByteFifo::default(),
            active: None,
            slave: SlaveShift::default(),
            clock_enabled: true,
            gated_at: None,
            num: 1,
            den: 1,
            end: None,
            rounding: 0,
        }
    }

    pub fn instance(&self) -> I {
        self.id
    }

    pub fn reset(&mut self) {
        *self = Self {
            clock_enabled: self.clock_enabled,
            port: self.port.take(),
            num: self.num,
            den: self.den,
            ..Self::new(self.id)
        }
    }

    pub fn writable_mask(&self, offset: u32) -> u32 {
        // H743 SVD except CSTART, TXPIE/DXPIE (HAL commands/enables)
        // and TSER (RM0433 §50.11.2).
        match offset {
            CR1 => 0x1ff01,
            CRCPOLY | UDRDR if self.id.capabilities().max_bits == 16 => 0xffff,
            CFG1 if self.id.capabilities().max_bits == 16 => 0x705f_dfff & !((1 << 4) | (1 << 20)),
            CR2 | TXDR | CRCPOLY | UDRDR => !0,
            CFG1 => 0x705f_dfff,
            CFG2 => 0xf7fe_80ff,
            IER => 0x7ff,
            IFCR => 0xff8,
            I2SCFGR if self.id.capabilities().i2s => 0x03ff_7fbf,
            _ => 0,
        }
    }

    pub fn bits(&self) -> u8 {
        if self.is_audio() {
            return self.audio_bits();
        }
        (self.cfg1 & CFG1_DSIZE_MASK) as u8 + 1
    }

    fn width(&self) -> usize {
        usize::from(self.bits().div_ceil(8))
    }

    // RM0433 §§50.4.11 and 50.9.10. APB padding never enters the FIFO.
    fn fifo_access(&self, bytes: usize) -> usize {
        // RM0433 §§50.11.8–9. Never assemble a frame from forbidden narrow accesses.
        match (bytes, self.width()) {
            (4, 3) => 3,
            (_, width) if bytes < width => 0,
            _ => bytes,
        }
    }

    fn data_shift(&self) -> u32 {
        if self.is_audio() && self.i2scfgr & I2SCFGR_DATFMT != 0 && self.audio_bits() == 24 {
            8
        } else {
            0
        }
    }

    fn packet(&self) -> usize {
        self.width() * (((self.cfg1 & CFG1_FTHLV_MASK) >> CFG1_FTHLV_SHIFT) as usize + 1)
    }

    fn capacity(&self) -> usize {
        self.id.capabilities().fifo_bytes
    }

    fn size(&self) -> u16 {
        if self.is_audio() { 0 } else { self.cr2 as u16 }
    }

    pub fn unsupported(&self) -> Option<&'static str> {
        if self.i2scfgr & I2SCFGR_I2SMOD != 0 {
            return self.audio_error();
        }
        if self.cr1 & CR1_SPE == 0 {
            return None;
        }
        if self.cfg2 & CFG2_MASTER == 0
            && (self.cfg1 & CFG1_UDRDET_MASK == CFG1_UDRDET_MASK
                || self.cfg1 & CFG1_UDRCFG_MASK == CFG1_UDRCFG_MASK)
        {
            return Some("SPI reserved underrun mode");
        }
        if self.cfg1 & CFG1_CRCEN != 0
            && (self.size() == 0
                || self.size() == u16::MAX
                || self.extension() == u16::MAX
                || self.crc_size() > self.id.capabilities().max_bits
                || !self.crc_size().is_multiple_of(self.bits())
                || self.crc_poly & 1 == 0
                || self.poly_width() < self.bits())
        {
            Some("SPI CRC configuration")
        } else if self.cfg2 & CFG2_SP_MASK > 1 << 19 {
            Some("SPI TI mode")
        } else if !(4..=self.id.capabilities().max_bits).contains(&self.bits()) {
            Some("SPI DSIZE")
        } else if self.packet() > self.capacity() / 2 {
            Some("SPI FTHLV exceeds half the FIFO")
        } else {
            None
        }
    }

    #[inline]
    fn status(&self) -> u32 {
        let sr = self.flags | (u32::from(self.remaining) << SR_CTSIZE_SHIFT);
        // While polling a single frame, neither FIFO needs packet or packing arithmetic.
        if self.cfg1 & CFG1_FTHLV_MASK == 0
            && self.cr2 as u16 == 0
            && (self.tx.len() | self.rx.len()) == 0
        {
            return sr | SR_TXP | if self.active.is_none() { SR_TXC } else { 0 };
        }
        self.buffered_status(sr)
    }

    // Keep packet accounting off the empty FIFO polling path.
    #[inline(never)]
    fn buffered_status(&self, mut sr: u32) -> u32 {
        let packet = self.packet();
        if (self.tx.len() + packet <= self.capacity()
            || self.remaining != 0 && self.tx_fits(packet))
            && (self.size() == 0 || self.flags & SR_TXTF == 0)
        {
            sr |= SR_TXP;
        }
        if self.rx.len() >= packet {
            sr |= SR_RXP;
            if sr & SR_TXP != 0 {
                sr |= SR_DXP;
            }
        }
        // RXWNE represents whole 32-bit words. RXPLVL counts complete
        // frames packed into the trailing partial word.
        if self.rx.len() >= 4 {
            sr |= SR_RXWNE;
        }
        if self.width() <= 2 {
            sr |= ((self.rx.len() % 4 / self.width()) as u32) << SR_RXPLVL_SHIFT;
        }
        let complete = if self.size() == 0 {
            self.active.is_none() && self.tx.is_empty()
        } else {
            self.flags & SR_EOT != 0
        };
        if complete {
            sr |= SR_TXC;
        }
        sr
    }

    pub fn irq_line(&self) -> bool {
        if self.ier == 0 {
            return false;
        }
        let sr = self.status();
        self.ier & sr != 0 || self.ier & IER_EOTIE != 0 && sr & (SR_SUSP | SR_TXC) != 0
    }

    pub fn tx_dma_request(&self) -> bool {
        self.cfg1 & CFG1_TXDMAEN != 0
            && self.cr1 & CR1_SPE != 0
            && self.transmit()
            && self.status() & SR_TXP != 0
            && !self.filled()
            && (self.size() == 0 || self.flags & SR_EOT == 0)
    }

    /// A packed DMA beat must fit atomically even when FTHLV is smaller.
    pub fn tx_dma_request_for(&self, width: usize) -> bool {
        // TXP guarantees room for one frame. Let the bus diagnose undersized beats.
        self.tx_dma_request() && (width <= self.width() || self.tx_fits(self.fifo_access(width)))
    }

    pub fn rx_dma_request(&self) -> bool {
        // RM0433 residual DMA service at EOT does not change the RXP threshold.
        self.cfg1 & CFG1_RXDMAEN != 0
            && (self.status() & SR_RXP != 0 || self.flags & SR_EOT != 0 && !self.rx.is_empty())
    }

    // Let fixed-offset register probes skip the address decoder.
    #[inline(always)]
    pub fn peek(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            CR1 => self.cr1 & !CR1_CSUSP,
            CR2 => self.cr2,
            CFG1 => self.cfg1,
            CFG2 => self.cfg2,
            IER => self.ier,
            SR => self.status(),
            CRCPOLY => self.crc_poly,
            TXCRC => self.tx_crc,
            RXCRC => self.rx_crc,
            UDRDR => self.udrdr,
            I2SCFGR => self.i2scfgr,
            _ => return None,
        })
    }

    pub fn read(&mut self, offset: u32, now: Tick) -> u32 {
        self.read_lanes(offset, !0, now)
    }

    pub fn read_lanes(&mut self, offset: u32, lanes: u32, _now: Tick) -> u32 {
        if offset == RXDR && lanes != 0 {
            let count = self.fifo_access(lanes.count_ones() as usize / 8);
            self.rx.pop_word(count) << self.data_shift() << lanes.trailing_zeros()
        } else {
            self.peek(offset).unwrap_or(0)
        }
    }

    // CTSIZE includes the shifter. Deriving the fill count this way also
    // accounts for partial writes and preloading before CSTART.

    fn extension(&self) -> u16 {
        if self.cfg2 & CFG2_MASTER != 0 {
            (self.cr2 >> CR2_TSER_SHIFT) as u16
        } else {
            0
        }
    }

    fn pending_frames(&self) -> usize {
        usize::from(self.remaining) + usize::from(self.extension())
    }

    // RM0433 §50.4.11. Ignore padding at each TSIZE boundary.
    fn tx_count(&self, bytes: usize) -> usize {
        if self.remaining == 0 {
            return bytes;
        }
        let left = usize::from(self.remaining) - usize::from(self.active.is_some());
        let boundary = left * self.width();
        let limit = if self.tx.len() < boundary {
            boundary
        } else {
            boundary + usize::from(self.extension()) * self.width()
        };
        bytes.min(limit.saturating_sub(self.tx.len()))
    }

    fn tx_fits(&self, bytes: usize) -> bool {
        let count = self.tx_count(bytes);
        count != 0 && self.tx.len() + count <= self.capacity()
    }

    fn filled(&self) -> bool {
        self.size() != 0
            && self.remaining != 0
            && self.tx.len() / self.width() + usize::from(self.active.is_some())
                >= self.pending_frames()
    }

    fn check_fill(&mut self) {
        if self.filled() {
            self.flags |= SR_TXTF;
            self.ier &= !(IER_TXPIE | IER_DXPIE);
        }
    }

    /// RM0433 §50.11.1. SUSPC acknowledges the flag independently of SPE.
    pub fn software_suspended(&self) -> bool {
        self.wait == MasterWait::Software
    }

    fn control(&mut self, value: u32) {
        let old = self.cr1;
        let enabled = old & CR1_SPE != 0;
        // CSTART and CSUSP are requests. A zero cannot cancel a running frame.
        self.cr1 = value | (self.cr1 & (CR1_CSTART | CR1_CSUSP));
        if enabled {
            self.cr1 = (self.cr1 & !CR1_IOLOCK) | (old & CR1_IOLOCK);
        }
        // RM0433: with software NSS, SSI is the level and SSIOP the active polarity.
        if self.cr1 & CR1_SPE != 0
            && (self.cr1 & CR1_SSI != 0) == (self.cfg2 & CFG2_SSIOP != 0)
            && self.cfg2 & (CFG2_MASTER | CFG2_SSM | CFG2_SP_MASK) == CFG2_MASTER | CFG2_SSM
        {
            self.flags |= SR_MODF;
            self.cfg2 &= !CFG2_MASTER;
        }
        if self.flags & SR_MODF != 0 {
            self.cr1 &= !(CR1_SPE | CR1_IOLOCK);
        }
        if self.software_suspended() || self.cfg2 & CFG2_MASTER == 0 {
            self.cr1 &= !(CR1_CSTART | CR1_CSUSP);
        }
        if self.cr1 & CR1_SPE == 0 {
            self.cr1 &= !(CR1_CSTART | CR1_CSUSP);
            if enabled {
                self.cr1 &= !CR1_IOLOCK;
                self.flags &= !(SR_OVR | SR_UDR | SR_CRCE);
            }
            self.crc_phase = false;
            self.wait = MasterWait::Ready;
            self.underrun_tail = false;
            self.active = None;
            self.slave = SlaveShift::default();
            self.gated_at = None;
            self.tx.clear();
            self.rx.clear();
            self.remaining = 0;
            self.end = None;
            self.rounding = 0;
        } else if !enabled
            || self.cr1 & CR1_CSTART != 0
                && self.remaining == 0
                && self.size() != 0
                && !self.crc_phase
        {
            self.remaining = self.size();
            if self.cfg1 & CFG1_CRCEN != 0 && self.poly_width() != 0 {
                let ones = u32::MAX >> (32 - self.poly_width());
                self.tx_crc = if self.cr1 & CR1_TCRCI != 0 { ones } else { 0 };
                self.rx_crc = if self.cr1 & CR1_RCRCI != 0 { ones } else { 0 };
            }
            if self.remaining != 0 {
                self.tx.truncate(self.pending_frames() * self.width());
            }
            self.check_fill();
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, lanes: u32, now: Tick) {
        let mask = self.writable_mask(offset);
        if lanes & mask == 0 {
            return;
        }
        let update = |old| merge(old, value, lanes, mask);
        match offset {
            CR1 if self.is_audio() => self.audio_control(update(self.cr1)),
            CR1 => self.control(update(self.cr1)),
            CR2 => {
                if self.cr1 & CR1_SPE == 0 {
                    self.cr2 = merge(self.cr2, value, lanes, CR2_TSIZE_MASK);
                }
                if lanes & CR2_TSER_MASK != 0 && self.cr2 & CR2_TSER_MASK == 0 {
                    self.cr2 = merge(self.cr2, value, lanes, CR2_TSER_MASK);
                    self.flags &= !SR_TSERF;
                }
            }
            IER => self.ier = update(self.ier),
            IFCR => {
                let clear = update(0);
                // RM0433 Fig. 625. Clearing at idle needs another frame of SCK
                // before the slave can shift newly queued data.
                if self.flags & clear & SR_UDR != 0
                    && !self.is_audio()
                    && self.slave.output.is_none()
                {
                    self.underrun_tail = true;
                }
                self.flags &= !clear;
            }
            TXDR if self.cr1 & CR1_SPE == 0 => return,
            TXDR => {
                let width = self.fifo_access(lanes.count_ones() as usize / 8);
                let count = self.tx_count(width);
                if self.tx.len() + count <= self.capacity() && self.flags & SR_TXTF == 0 {
                    self.tx
                        .push_word(value >> lanes.trailing_zeros() >> self.data_shift(), count);
                    self.check_fill();
                }
            }
            // RM0433 configuration window, as used by stm32h7xx-hal
            // setup_transaction. DMA enables remain accessible for stream control.
            CFG1 if self.cr1 & CR1_SPE != 0 => {
                self.cfg1 = merge(self.cfg1, value, lanes, CFG1_TXDMAEN | CFG1_RXDMAEN)
            }
            _ if self.cr1 & CR1_SPE != 0 => return,
            CFG1 => self.cfg1 = update(self.cfg1),
            CFG2 if self.cr1 & CR1_IOLOCK == 0 => self.cfg2 = update(self.cfg2),
            CRCPOLY => self.crc_poly = update(self.crc_poly),
            UDRDR => self.udrdr = update(self.udrdr),
            I2SCFGR => {
                self.i2scfgr = update(self.i2scfgr);
                self.audio = None;
            }
            _ => return,
        }
        self.start(now);
    }

    pub fn kernel_ratio(&self) -> Option<(u64, u64)> {
        self.clock_enabled.then_some((self.num, self.den))
    }
    pub fn set_clock_enabled(&mut self, enabled: bool, now: Tick) {
        if enabled == self.clock_enabled {
            return;
        }
        if let Some(t) = &mut self.slave.release {
            t.0 = if enabled {
                now.0.saturating_add(t.0)
            } else {
                t.0.saturating_sub(now.0)
            };
        }
        self.clock_enabled = enabled;
        if self.is_audio() {
            self.gate_audio(enabled, now);
            return;
        }
        if let Some(frame) = &mut self.active {
            if !enabled {
                self.gated_at = Some(now);
            } else if let Some(gated_at) = self.gated_at.take() {
                // The CKIN counter and CPU clock have independent epochs.
                let remaining = frame.end.0.saturating_sub(gated_at.0);
                frame.end = Tick(now.0.saturating_add(remaining));
                self.end = Some(frame.end);
            }
        } else if self.waiting_pulse() {
            if !enabled {
                self.gated_at = Some(now);
            } else if let Some(gated) = self.gated_at.take()
                && let Some(end) = &mut self.end
            {
                end.0 = end.0.saturating_add(now.0.saturating_sub(gated.0));
            }
        }
        self.start(now);
    }

    /// RCC switches preserve unshifted kernel cycles, even when the CPU
    /// tick counter and an external clock use different epochs.
    pub fn switch_kernel_ratio(&mut self, num: u64, den: u64, now: Tick) {
        let (num, den) = (num.max(1), den.max(1));
        if (num, den) != (self.num, self.den)
            && let Some(frame) = &mut self.active
        {
            let base = self.gated_at.unwrap_or(now);
            let remaining = u128::from(frame.end.0.saturating_sub(base.0)) * u128::from(self.den);
            let cycles = remaining
                .saturating_sub(u128::from(self.rounding))
                .div_ceil(u128::from(self.num));
            let duration = cycles.saturating_mul(u128::from(num));
            let ticks = duration.div_ceil(u128::from(den));
            let rounding = (ticks.saturating_mul(u128::from(den)) - duration) as u64;
            frame.end = Tick(
                base.0
                    .saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX)),
            );
            self.end = Some(frame.end);
            if let Some(e) = &mut frame.edges {
                (e.num, e.den, e.rounding) = (num, den, rounding);
            }
            (self.num, self.den, self.rounding) = (num, den, rounding);
        } else {
            self.set_kernel_ratio(num, den, now);
        }
    }

    pub fn set_kernel_ratio(&mut self, num: u64, den: u64, now: Tick) {
        let ratio = (num.max(1), den.max(1));
        if ratio != (self.num, self.den) {
            (self.num, self.den) = ratio;
            // A new clock domain starts on the existing integer deadline.
            self.rounding = 0;
            self.reset_audio_phase();
        }
        self.start(now);
    }

    /// Keep the remaining phase duration across a system clock stop.
    pub fn skip_gated_interval(&mut self, delta: u64) {
        if self.clock_enabled {
            if self.is_audio() {
                self.gate_audio(true, Tick(delta));
                return;
            }
            if let Some(t) = &mut self.slave.release {
                t.0 = t.0.saturating_add(delta);
            }
            if let Some(end) = &mut self.end {
                end.0 = end.0.saturating_add(delta);
            }
            if let Some(frame) = &mut self.active {
                frame.end.0 = frame.end.0.saturating_add(delta);
            }
        }
    }
    #[inline]
    pub fn next_event(&self) -> Option<Tick> {
        if !self.clock_enabled {
            return self.external.as_ref().and_then(|x| x.due());
        }
        if self.is_audio() {
            return self.audio_due();
        }
        let active = self
            .active
            .as_ref()
            .map(|f| self.edge_deadline(f))
            .or(self.slave.release)
            .or_else(|| self.pulse_deadline());
        if let Some(due) = self.external.as_ref().and_then(|e| e.due()) {
            Some(active.map_or(due, |t| t.min(due)))
        } else {
            active
        }
    }

    fn stop(&mut self, flag: u32) {
        if self.waiting_pulse() {
            self.wait = MasterWait::Ready;
            self.gated_at = None;
        }
        self.flags |= flag;
        self.cr1 &= !(CR1_CSUSP | CR1_CSTART);
        self.end = None;
        self.rounding = 0;
    }

    fn lsb_first(&self) -> bool {
        self.cfg2 & (CFG2_SP_MASK | CFG2_LSBFRST) == CFG2_LSBFRST
    }

    fn comm(&self) -> u32 {
        (self.cfg2 & CFG2_COMM_MASK) >> CFG2_COMM_SHIFT
    }
    #[inline(always)]
    fn receive(&self) -> bool {
        if self.is_audio() {
            return matches!(self.audio_mode(), 1 | 3 | 4 | 5);
        }
        match self.comm() {
            1 => false,
            3 => self.cr1 & CR1_HDDIR == 0,
            _ => true,
        }
    }
    #[inline(always)]
    fn transmit(&self) -> bool {
        if self.is_audio() {
            return matches!(self.audio_mode(), 0 | 2 | 4 | 5);
        }
        match self.comm() {
            2 => false,
            3 => self.cr1 & CR1_HDDIR != 0,
            _ => true,
        }
    }
    fn crc_size(&self) -> u8 {
        ((self.cfg1 & CFG1_CRCSIZE_MASK) >> CFG1_CRCSIZE_SHIFT) as u8 + 1
    }
    fn poly_width(&self) -> u8 {
        if self.cr1 & CR1_CRC33_17 != 0 {
            self.id.capabilities().max_bits
        } else {
            31u8.saturating_sub(self.crc_poly.leading_zeros() as u8)
        }
    }
    fn pattern(&self, value: u32) -> u32 {
        let size = self.crc_size();
        let width = self.poly_width();
        (value >> width.saturating_sub(size)) << size.saturating_sub(width)
    }
    fn frame_bits(&self) -> u8 {
        if self.crc_phase {
            self.crc_size()
        } else {
            self.bits()
        }
    }
    fn outgoing(&mut self) -> u32 {
        if !self.transmit() {
            return 0;
        }
        if self.crc_phase {
            return self.pattern(self.tx_crc);
        }
        if self.cfg2 & CFG2_MASTER == 0
            && (self.underrun_tail || self.flags & SR_UDR != 0 || self.tx.len() < self.width())
        {
            self.underrun_tail = false;
            // End-of-frame and NSS detection have their own capture points.
            if self.cfg1 & CFG1_UDRDET_MASK == 0 && self.tx.len() < self.width() {
                self.flags |= SR_UDR;
            }
            return self.underrun_word();
        }
        self.tx.pop_word(self.width())
    }
    fn underrun_word(&self) -> u32 {
        match (self.cfg1 & CFG1_UDRCFG_MASK) >> CFG1_UDRCFG_SHIFT {
            1 => {
                if self.receive() {
                    self.last_rx
                } else {
                    0
                }
            }
            2 => self.last_tx,
            _ => self.udrdr,
        }
    }
    pub fn select_external(&mut self) {
        if self.cfg2 & (CFG2_MASTER | CFG2_SSM) == 0
            && self.cr1 & CR1_SPE != 0
            && self.transmit()
            && self.cfg1 & CFG1_UDRDET_MASK == 2 << CFG1_UDRDET_SHIFT
            && self.tx.len() < self.width()
        {
            self.flags |= SR_UDR;
        }
    }
    /// An active hardware NSS input immediately releases a multimaster bus.
    pub fn master_conflict(&mut self) -> bool {
        if !self.is_audio()
            && self.cr1 & CR1_SPE != 0
            && self.cfg2 & (CFG2_MASTER | CFG2_SSM | CFG2_SSOE | CFG2_SP_MASK) == CFG2_MASTER
        {
            self.flags |= SR_MODF;
            self.cfg2 &= !CFG2_MASTER;
            self.control(self.cr1 & !CR1_SPE);
            return true;
        }
        false
    }

    // RM0433 §50.6. Slave transfers use the peer's SCK even without spi_ker_ck.
    pub fn slave_frame(&mut self, wire: u32, bits: u8) -> Option<u32> {
        if self.is_audio()
            || self.master_conflict()
            || self.cr1 & CR1_SPE == 0
            || self.cfg2 & CFG2_MASTER != 0
            || self.unsupported().is_some()
            || self.cfg2 & (CFG2_SSM | CFG2_SP_MASK) == CFG2_SSM
                && (self.cr1 & CR1_SSI != 0) != (self.cfg2 & CFG2_SSIOP != 0)
            || self.size() != 0 && self.remaining == 0 && !self.crc_phase
        {
            return None;
        }
        if self.frame_bits() != bits {
            if self.cfg2 & CFG2_SP_MASK != 0 {
                self.flags |= SR_TIFRE;
            }
            return None;
        }
        let detection = (self.cfg1 & CFG1_UDRDET_MASK) >> CFG1_UDRDET_SHIFT;
        // RM0433 calls the extra frame at start-of-frame detection unpredictable.
        let dummy = detection == 0
            && self.flags & SR_UDR == 0
            && !self.crc_phase
            && self.tx.len() < self.width();
        let word = self.outgoing();
        let lsb = self.lsb_first();
        self.finish_slave(word, engine::wire_order(wire, bits, lsb));
        (self.transmit() && !dummy).then(|| engine::wire_order(word, bits, lsb))
    }

    fn finish_slave(&mut self, word: u32, reply: u32) {
        self.finish(word, reply);
        if self.cfg1 & CFG1_UDRDET_MASK == 1 << CFG1_UDRDET_SHIFT
            && self.transmit()
            && !self.crc_phase
            && self.tx.len() < self.width()
            && (self.size() == 0 || self.remaining != 0)
        {
            self.flags |= SR_UDR;
        }
    }

    fn ti(&self) -> bool {
        self.cfg2 & CFG2_SP_MASK == 1 << CFG2_SP_SHIFT
    }

    // RM0433 Fig.624 samples the pulse with the preceding LSB.
    fn slave_ti(&mut self, now: Tick, fs: bool, clock: bool, data: bool) -> Option<bool> {
        if clock == self.slave.clock {
            return self.slave.drive;
        }
        self.slave.clock = clock;
        if !self.slave.selected {
            if !clock && fs && (self.size() == 0 || self.remaining != 0 || self.crc_phase) {
                self.select_external();
                self.slave.selected = true;
                self.slave.release = None;
                self.slave.drive = None;
            }
            return self.slave.drive;
        }
        let bits = self.frame_bits();
        if clock {
            if self.slave.output.is_none() {
                self.slave.output = Some(self.outgoing());
            }
            self.slave.drive = self
                .transmit()
                .then(|| self.slave.output.unwrap() & (1 << (bits - 1 - self.slave.samples)) != 0);
        } else {
            self.slave.input = (self.slave.input << 1) | u32::from(data);
            self.slave.samples += 1;
            if self.slave.samples == bits {
                let word = self.slave.output.take().unwrap_or_default();
                let input = std::mem::take(&mut self.slave.input);
                self.slave.samples = 0;
                self.finish_slave(word, input);
                self.slave.selected =
                    fs && (self.size() == 0 || self.remaining != 0 || self.crc_phase);
                if !self.slave.selected && self.slave.drive.is_some() {
                    // RM0433 §50.5.1 gives two to four kernel cycles of resynchronization.
                    let cycles = (1u128 << (self.cfg1 >> CFG1_MBR_SHIFT)) + 3;
                    let delay = (cycles * u128::from(self.num)).div_ceil(u128::from(self.den));
                    let base = if self.clock_enabled { now.0 } else { 0 };
                    self.slave.release = Some(Tick(
                        base.saturating_add(u64::try_from(delay).unwrap_or(u64::MAX)),
                    ));
                }
            } else if fs {
                self.flags |= SR_TIFRE;
            }
        }
        self.slave.drive
    }

    /// Sample slave pads after the SoC has settled the levels for this tick.
    pub fn slave_pads(&mut self, nss: bool, clock: bool, data: bool) -> Option<bool> {
        self.slave_pads_at(Tick(0), nss, clock, data)
    }
    /// With a pin clock the gated countdown is in kernel cycles.
    pub fn clock_miso_release(&mut self) -> bool {
        if !self.clock_enabled
            && let Some(left) = &mut self.slave.release
        {
            left.0 = left.0.saturating_sub(1);
            if left.0 == 0 {
                self.slave.release = None;
                self.slave.drive = None;
                return true;
            }
        }
        false
    }
    pub fn release_miso(&mut self, now: Tick) -> bool {
        if self.clock_enabled && self.slave.release.is_some_and(|t| t <= now) {
            self.slave.release = None;
            self.slave.drive = None;
            return true;
        }
        false
    }
    pub fn slave_pads_at(&mut self, now: Tick, nss: bool, clock: bool, data: bool) -> Option<bool> {
        if self.cr1 & CR1_SPE == 0
            || self.cfg2 & CFG2_MASTER != 0
            || self.is_audio()
            || self.unsupported().is_some()
        {
            return None;
        }
        if self.ti() {
            self.release_miso(now);
            return self.slave_ti(now, nss, clock, data);
        }
        let software = self.cfg2 & CFG2_SSM != 0;
        let level = if software {
            self.cr1 & CR1_SSI != 0
        } else {
            nss
        };
        if level != (self.cfg2 & CFG2_SSIOP != 0) {
            self.slave = SlaveShift {
                armed: true,
                clock,
                ..Default::default()
            };
            return None;
        }
        if !self.slave.selected {
            if !software && !self.slave.armed {
                return None;
            }
            self.select_external();
            self.slave.selected = true;
            self.slave.clock = clock;
        }
        if self.size() != 0 && self.remaining == 0 && !self.crc_phase {
            return None;
        }
        let changed = self.slave.clock != clock;
        self.slave.clock = clock;
        let leading = clock != (self.cfg2 & CFG2_CPOL != 0);
        let second = self.cfg2 & CFG2_CPHA != 0;
        let bits = self.frame_bits();
        let lsb = self.lsb_first();
        if changed && leading && self.slave.output.is_none() {
            self.slave.output = Some(self.outgoing());
        }
        if changed && leading != second {
            self.slave.input = (self.slave.input << 1) | u32::from(data);
            self.slave.samples += 1;
            if self.slave.samples == bits {
                let word = self.slave.output.take().unwrap_or_default();
                let input = std::mem::take(&mut self.slave.input);
                self.slave.samples = 0;
                self.finish_slave(word, engine::wire_order(input, bits, lsb));
            }
        } else if self.transmit() && leading == second {
            // CPHA=0 exposes the first bit before the first clock consumes the FIFO.
            let word = self.slave.output.unwrap_or_else(|| {
                if self.crc_phase {
                    self.pattern(self.tx_crc)
                } else if !self.underrun_tail
                    && self.tx.len() >= self.width()
                    && self.flags & SR_UDR == 0
                {
                    self.tx.clone().pop_word(self.width())
                } else {
                    self.underrun_word()
                }
            });
            let wire = engine::wire_order(word, bits, lsb);
            self.slave.drive = Some(wire & (1 << (bits - self.slave.samples - 1)) != 0);
        }
        self.slave.drive
    }

    fn start(&mut self, now: Tick) {
        if self.is_audio() {
            self.config_audio(now);
            return;
        }
        if self.active.is_some() || self.cr1 & CR1_SPE == 0 {
            return;
        }
        if self.cr1 & CR1_CSUSP != 0 {
            self.wait = if self.cr1 & CR1_CSTART != 0 {
                MasterWait::Software
            } else {
                MasterWait::Ready
            };
            self.stop(SR_SUSP);
            return;
        }
        if self.cfg2 & CFG2_MASTER == 0
            || self.cr1 & CR1_CSTART == 0
            || !self.clock_enabled
            || self.unsupported().is_some()
        {
            return;
        }
        let width = self.width();
        // RM0433 §50.11.1. Keep CSTART until firmware drains the FIFO and clears SUSP.
        if self.cr1 & CR1_MASRX != 0
            && !self.crc_phase
            && self.receive()
            && self.rx.len() + width > self.capacity()
        {
            self.flags |= SR_SUSP;
        }
        if !self.crc_phase
            && (self.transmit() && self.tx.len() < width
                || self.cr1 & CR1_MASRX != 0 && self.flags & SR_SUSP != 0)
        {
            // A TI word can overlap its sync pulse with the preceding LSB
            // only if the next word was ready at that edge.
            if self.ti() {
                self.end = None;
                self.rounding = 0;
            }
            return;
        }
        let br = self.cfg1 >> CFG1_MBR_SHIFT;
        // HAL assertion_delay is a hardware SS setup delay. MIDI is a
        // minimum gap: time already spent waiting for TX data counts.
        let idle = if self.ti() {
            u32::from(self.end.is_none())
        } else if self.end.is_some() {
            (self.cfg2 & CFG2_MIDI_MASK) >> CFG2_MIDI_SHIFT
        } else if self.cfg2 & CFG2_SSOE != 0 {
            self.cfg2 & CFG2_MSSI_MASK
        } else {
            0
        };
        let scaled = |bits| u128::from(engine::frame_cycles(bits, br)) * u128::from(self.num);
        let den = u128::from(self.den);
        let elapsed = u128::from(now.0.saturating_sub(self.end.unwrap_or(now).0)) * den;
        let credit = u128::from(self.rounding);
        let delay = scaled(idle as u8) + scaled(self.frame_bits());
        // A burst can complete several frames on the same CPU tick.
        // Keep unused rounding credit even when it covers the entire frame.
        let ticks = if elapsed == 0 && credit >= delay {
            self.rounding = (credit - delay) as u64;
            0
        } else {
            let duration = if elapsed == 0 {
                delay - credit
            } else {
                scaled(self.frame_bits()) + scaled(idle as u8).saturating_sub(elapsed + credit)
            };
            let ticks = duration.div_ceil(den);
            self.rounding = (ticks * den - duration) as u64;
            ticks
        };
        let end = Tick(
            now.0
                .saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX)),
        );
        self.end = Some(end);
        self.active = Some(Frame {
            end,
            word: self.outgoing(),
            edges: None,
        });
        if self.waiting_pulse() {
            self.observe_edges();
            self.active.as_mut().unwrap().edges.as_mut().unwrap().select =
                if self.wait == MasterWait::Inactive {
                    SelectPhase::Inactive
                } else {
                    SelectPhase::BeforePulse
                };
            self.wait = MasterWait::Ready;
        }
    }

    // Work back from the exact frame end to keep MSSI, MIDI and fractional clocks
    // identical to the frame path, including across a gated interval.
    #[inline]
    fn edge_deadline(&self, frame: &Frame) -> Tick {
        let Some(edges) = &frame.edges else {
            return frame.end;
        };
        self.observed_deadline(frame, edges)
    }

    #[inline(never)]
    fn observed_deadline(&self, frame: &Frame, edges: &MasterShift) -> Tick {
        // Fig. 620 places the pulse one half cycle later with CPHA=1.
        let data = 2 * self.frame_bits();
        let offset = u8::from(self.cfg2 & CFG2_CPHA != 0);
        let left = match edges.select {
            SelectPhase::BeforePulse => data + 1 + 2 * self.pulse_periods() - offset,
            SelectPhase::Inactive => data + 1 - offset,
            SelectPhase::Data => data + 2 * u8::from(self.ti()) - edges.count - 1,
        };
        let br = self.cfg1 >> CFG1_MBR_SHIFT;
        let back = (((u128::from(left) * u128::from(edges.num)) << br)
            + u128::from(edges.rounding))
            / u128::from(edges.den);
        Tick(
            frame
                .end
                .0
                .saturating_sub(u64::try_from(back).unwrap_or(u64::MAX)),
        )
    }

    fn pulse_periods(&self) -> u8 {
        if self.cfg2 & (CFG2_SP_MASK | CFG2_SSOE | CFG2_SSM | CFG2_SSOM) != CFG2_SSOE | CFG2_SSOM {
            return 0;
        }
        (((self.cfg2 & CFG2_MIDI_MASK) >> CFG2_MIDI_SHIFT) as u8).saturating_sub(1)
    }
    fn waiting_pulse(&self) -> bool {
        matches!(self.wait, MasterWait::BeforePulse | MasterWait::Inactive)
    }

    // The previous word fixes the pulse timing even before TXDR is refilled.
    fn pulse_deadline(&self) -> Option<Tick> {
        if !self.waiting_pulse() {
            return None;
        }
        let mut halves = 1 + u128::from(self.cfg2 & CFG2_CPHA != 0);
        if self.wait == MasterWait::Inactive {
            halves += 2 * u128::from(self.pulse_periods());
        }
        let scaled = (halves * u128::from(self.num)) << (self.cfg1 >> CFG1_MBR_SHIFT);
        let ticks = scaled
            .saturating_sub(u128::from(self.rounding))
            .div_ceil(u128::from(self.den));
        Some(Tick(
            self.end?
                .0
                .saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX)),
        ))
    }

    pub fn nss_active(&self) -> bool {
        self.cr1 & CR1_CSTART != 0
            && self.wait != MasterWait::Inactive
            && !matches!(self.active.as_ref().and_then(|f| f.edges.as_ref()),Some(e) if matches!(e.select,SelectPhase::Inactive))
    }
    pub fn observing_edges(&self) -> bool {
        self.waiting_pulse() || self.active.as_ref().is_some_and(|f| f.edges.is_some())
    }

    pub fn initial_mosi(&self) -> Option<bool> {
        let frame = self.active.as_ref()?;
        if self.ti() || !self.transmit() || self.cfg2 & CFG2_CPHA != 0 {
            return None;
        }
        let bits = self.frame_bits();
        let wire = engine::wire_order(frame.word, bits, self.lsb_first());
        Some(wire & (1 << (bits - 1)) != 0)
    }

    /// Begin observing when a frame enters the shifter.
    pub fn observe_edges(&mut self) -> bool {
        let Some(frame) = &mut self.active else {
            return false;
        };
        if frame.edges.is_some() {
            return false;
        }
        frame.edges = Some(MasterShift {
            select: SelectPhase::Data,
            count: 0,
            received: 0,
            num: self.num,
            den: self.den,
            rounding: self.rounding,
        });
        true
    }

    /// The callback settles clock and data together before returning the input level.
    pub fn sync_edges(&mut self, now: Tick, mut exchange: impl FnMut(bool, Option<bool>) -> bool) {
        self.sync_selected_edges(now, |ck, data, _| exchange(ck, data));
    }

    pub fn sync_selected_edges(
        &mut self,
        now: Tick,
        mut exchange: impl FnMut(bool, Option<bool>, bool) -> bool,
    ) {
        self.sync_timed_edges(now, |_, ck, data, fs| exchange(ck, data, fs));
    }
    pub fn sync_timed_edges(
        &mut self,
        now: Tick,
        exchange: impl FnMut(Tick, bool, Option<bool>, bool) -> bool,
    ) {
        self.sync_probed_edges(now, None::<&mut super::spi::Disconnected>, exchange);
    }

    /// Keep a frame component's side effects at the last edge even with passive probes.
    pub fn sync_probed_edges(
        &mut self,
        now: Tick,
        mut peer: Option<&mut impl SpiBus>,
        mut exchange: impl FnMut(Tick, bool, Option<bool>, bool) -> bool,
    ) {
        let ti = self.ti();
        let idle = !ti && self.cfg2 & CFG2_CPOL != 0;
        let second = ti || self.cfg2 & CFG2_CPHA != 0;
        let lsb = self.lsb_first();
        while self.clock_enabled
            && let Some(at) = self
                .active
                .as_ref()
                .map(|f| self.edge_deadline(f))
                .filter(|t| *t <= now)
        {
            let bits = self.frame_bits();
            let transmit = self.transmit();
            let pulse = ti
                && self.cr1 & CR1_CSUSP == 0
                && !self.crc_phase
                && (if self.remaining == 1 && self.extension() == 0 {
                    self.cfg1 & CFG1_CRCEN != 0
                } else {
                    (!transmit || self.tx.len() >= self.width())
                        && (self.cr1 & CR1_MASRX == 0
                            || !self.receive()
                            || self.rx.len() + 2 * self.width() <= self.capacity())
                });
            let frame = self.active.as_mut().unwrap();
            let Some(edges) = &mut frame.edges else { break };
            if !matches!(edges.select, SelectPhase::Data) {
                let inactive = matches!(edges.select, SelectPhase::BeforePulse);
                edges.select = if inactive {
                    SelectPhase::Inactive
                } else {
                    SelectPhase::Data
                };
                let first = if inactive { None } else { self.initial_mosi() };
                exchange(at, idle, first, inactive);
                continue;
            }
            let leading = edges.count % 2 == 0;
            if ti && edges.count < 2 {
                exchange(at, leading, None, true);
                edges.count += 1;
                continue;
            }
            let index = (edges.count - 2 * u8::from(ti) + u8::from(!second && !leading)) / 2;
            let wire = engine::wire_order(frame.word, bits, lsb);
            let data = transmit.then(|| wire & (1 << (bits - 1 - index.min(bits - 1))) != 0);
            let input = exchange(at, idle != leading, data, pulse && index + 1 == bits);
            if leading != second {
                edges.received = (edges.received << 1) | u32::from(input);
            }
            edges.count += 1;
            if edges.count == (bits + u8::from(ti)) * 2 {
                let sampled = engine::wire_order(edges.received, bits, lsb);
                let frame = self.active.take().unwrap();
                let reply = match &mut peer {
                    Some(p) => engine::exchange_word(*p, frame.word, bits, lsb),
                    None => sampled,
                };
                self.finish(frame.word, reply);
                if let Some(p) = &mut peer
                    && (ti || self.pulse_periods() != 0 && self.cr1 & CR1_CSTART != 0)
                {
                    p.pulse();
                }
                if frame.end.0 == u64::MAX {
                    break;
                }
                self.start(frame.end);
                if self.observe_edges() {
                    let interleave = self.pulse_periods() != 0;
                    let next = self.active.as_mut().unwrap().edges.as_mut().unwrap();
                    if ti {
                        next.count = 2;
                    } else if interleave {
                        next.select = SelectPhase::BeforePulse;
                    }
                } else if self.cr1 & CR1_CSTART != 0 && self.pulse_periods() != 0 {
                    self.wait = MasterWait::BeforePulse;
                }
            }
        }
        while self.clock_enabled
            && let Some(at) = self.pulse_deadline().filter(|at| *at <= now)
        {
            let inactive = self.wait == MasterWait::BeforePulse;
            self.wait = if inactive {
                MasterWait::Inactive
            } else {
                MasterWait::Ready
            };
            exchange(at, idle, None, inactive);
        }
    }

    pub fn sync_wired(&mut self, now: Tick, slave: &mut Self) {
        let ti = self.cfg2 & CFG2_SP_MASK != 0;
        let peer_ti = slave.cfg2 & CFG2_SP_MASK != 0;
        let selected = slave.cfg2 & CFG2_SSM != 0
            || self.cfg2 & (CFG2_SSOE | CFG2_SSM) == CFG2_SSOE
                && (self.cfg2 ^ slave.cfg2) & CFG2_SSIOP == 0;
        if ti && peer_ti
            || !ti
                && !peer_ti
                && selected
                && (self.cfg2 ^ slave.cfg2) & (CFG2_CPOL | CFG2_CPHA) == 0
        {
            self.sync(now, slave);
        } else {
            if peer_ti && self.active.as_ref().is_some_and(|f| f.end <= now) {
                slave.flags |= SR_TIFRE;
            }
            self.sync(now, &mut crate::ip::spi::Disconnected);
        }
    }
    pub fn sync(&mut self, now: Tick, peer: &mut impl SpiBus) {
        if self.is_audio() {
            self.sync_audio(now, false);
            return;
        }
        self.release_miso(now);
        if self.external.is_some() {
            let mut external = self.external.take().unwrap();
            external.advance(now, |w, b, _| (self.slave_frame(w, b), self.frame_bits()));
            self.external = Some(external);
        }
        while self.clock_enabled && self.active.as_ref().is_some_and(|f| f.end <= now) {
            let frame = self.active.take().unwrap();
            let reply =
                engine::exchange_word(peer, frame.word, self.frame_bits(), self.lsb_first());
            self.finish(frame.word, reply);
            if self.cfg2 & CFG2_SP_MASK != 0
                || self.pulse_periods() != 0 && self.cr1 & CR1_CSTART != 0
            {
                peer.pulse();
            }
            if frame.end.0 == u64::MAX {
                break;
            }
            self.start(frame.end);
        }
    }

    fn finish(&mut self, word: u32, reply: u32) {
        if self.crc_phase {
            if self.receive() && reply != self.pattern(self.rx_crc) {
                self.flags |= SR_CRCE;
            }
            self.crc_phase = false;
        } else {
            if self.cfg2 & CFG2_MASTER == 0 {
                self.last_rx = reply;
                self.last_tx = word;
            }
            if self.cfg1 & CFG1_CRCEN != 0 {
                let (width, bits) = (self.poly_width(), self.bits());
                let lsb = self.lsb_first();
                let update = |state, data| crc(state, self.crc_poly, width, data, bits, lsb);
                if self.transmit() {
                    self.tx_crc = update(self.tx_crc, word);
                }
                if self.receive() {
                    self.rx_crc = update(self.rx_crc, reply);
                }
            }
            if self.receive() {
                let width = self.width();
                if self.flags & SR_OVR != 0 || self.rx.len() + width > self.capacity() {
                    self.flags |= SR_OVR
                } else {
                    self.rx.push_word(reply, width);
                }
            }
            if self.remaining == 0 {
                return;
            }
            self.remaining -= 1;
            if self.remaining != 0 {
                return;
            }
            // Reload before CRC and EOT so NSS and clock phase span the whole message.
            let extension = self.extension();
            if extension != 0 {
                self.remaining = extension;
                self.cr2 = u32::from(extension);
                self.flags |= SR_TSERF;
                return;
            }
            if self.cfg1 & CFG1_CRCEN != 0 {
                self.crc_phase = true;
                return;
            }
        }
        if self.cr1 & CR1_CSUSP != 0 {
            self.wait = MasterWait::Software;
            self.flags |= SR_SUSP;
        }
        self.stop(SR_EOT);
    }
}

impl<I: SpiV3Instance> RestoreState for SpiV3<I> {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.external.as_ref().is_some_and(|x| !x.valid()) {
            return Err(mimop::state::StateError::InvalidState(
                "SPI host transfer".into(),
            ));
        }
        let regs = [
            (CR1, self.cr1),
            (CR2, self.cr2),
            (CFG1, self.cfg1),
            (CFG2, self.cfg2),
            (IER, self.ier),
            (CRCPOLY, self.crc_poly),
            (UDRDR, self.udrdr),
            (I2SCFGR, self.i2scfgr),
        ];
        if self.num == 0
            || self.rounding >= self.den
            || self.end.is_none() && self.rounding != 0
            || self.gated_at.is_some()
                != (!self.clock_enabled && (self.active.is_some() || self.waiting_pulse()))
            || self.waiting_pulse()
                && (self.end.is_none()
                    || self.is_audio()
                    || self.active.is_some()
                    || self.pulse_periods() == 0
                    || self.cfg2 & CFG2_MASTER == 0)
            || regs.iter().any(|&(r, v)| v & !self.writable_mask(r) != 0)
            || self.flags
                & !(SR_TSERF
                    | SR_EOT
                    | SR_TXTF
                    | SR_OVR
                    | SR_MODF
                    | SR_SUSP
                    | SR_CRCE
                    | SR_UDR
                    | SR_TIFRE)
                != 0
            || self.tx.len() > self.capacity()
            || self.rx.len() > self.capacity()
            || self.flags & SR_MODF != 0 && self.cr1 & (CR1_SPE | CR1_IOLOCK) != 0
            || !self.audio_valid()
            || self.slave.release.is_some()
                && (self.slave.selected
                    || !self.ti()
                    || self.slave.drive.is_none()
                    || self.cr1 & CR1_SPE == 0
                    || self.cfg2 & CFG2_MASTER != 0)
            || self.slave.samples >= self.frame_bits()
            || self.slave.samples != 0 && self.slave.output.is_none()
            || self.slave.selected && (self.cr1 & CR1_SPE == 0 || self.cfg2 & CFG2_MASTER != 0)
            || self.underrun_tail
                && (self.is_audio() || self.cfg2 & CFG2_MASTER != 0 || self.cr1 & CR1_SPE == 0)
            || self.software_suspended()
                && (self.is_audio()
                    || self.cfg2 & CFG2_MASTER == 0
                    || self.cr1 & (CR1_SPE | CR1_CSTART | CR1_CSUSP) != CR1_SPE)
            || self.remaining > self.size()
            || self.end.is_some() && self.cr1 & CR1_CSTART == 0
            || !self.is_audio() && self.cr1 & CR1_CSUSP != 0 && self.active.is_none()
            || self.remaining != 0
                && self.tx.len() + usize::from(self.active.is_some()) * self.width()
                    > self.pending_frames() * self.width()
            || self.cr1 & CR1_SPE == 0
                && (self.remaining != 0 || self.cr1 & (CR1_CSTART | CR1_CSUSP) != 0)
            || self.active.as_ref().is_some_and(|f| {
                self.end != Some(f.end)
                    || f.edges.as_ref().is_some_and(|e| {
                        e.count >= 2 * (self.frame_bits() + u8::from(self.ti()))
                            || !matches!(e.select, SelectPhase::Data)
                                && (e.count != 0 || self.pulse_periods() == 0)
                            || e.num == 0
                            || e.rounding >= e.den
                    })
                    || self.cr1 & CR1_CSTART == 0
                    || self.unsupported().is_some()
                    || self.size() != 0 && self.remaining == 0 && !self.crc_phase
            })
        {
            return Err(StateError::InvalidState("SPI v3 state".into()));
        }
        Ok(())
    }

    fn rebuild_caches(&mut self) {}
}
