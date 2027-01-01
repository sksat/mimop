//! Frame scheduler for RM0383 §20 and RM0008 §25.
mod audio;
mod edges;
pub use edges::sample_external;
mod transfer;
use crate::ip::merge;
pub use audio::I2sPins;
use mimop::time::Tick;
use serde::{Deserialize, Serialize};
pub use transfer::External;
pub(crate) use transfer::crc;

pub(crate) mod engine;

pub mod reg {
    pub const CR1: u32 = 0;
    pub const CR2: u32 = 4;
    pub const SR: u32 = 8;
    pub const DR: u32 = 12;
    pub const CRCPR: u32 = 16;
    pub const RXCRCR: u32 = 20;
    pub const TXCRCR: u32 = 24;
    pub const I2SCFGR: u32 = 28;
    pub const I2SPR: u32 = 32;
}

use reg::*;
pub mod bit {
    pub const CR1_CPHA: u32 = 1 << 0;
    pub const CR1_CPOL: u32 = 1 << 1;
    pub const CR1_MSTR: u32 = 1 << 2;
    pub const CR1_SPE: u32 = 1 << 6;
    pub const CR1_LSBFIRST: u32 = 1 << 7;
    pub const CR1_SSI: u32 = 1 << 8;
    pub const CR1_SSM: u32 = 1 << 9;
    pub const CR1_RXONLY: u32 = 1 << 10;
    pub const CR1_DFF: u32 = 1 << 11;
    pub const CR1_CRCNEXT: u32 = 1 << 12;
    pub const CR1_CRCEN: u32 = 1 << 13;
    pub const CR1_BIDIOE: u32 = 1 << 14;
    pub const CR1_BIDIMODE: u32 = 1 << 15;
    pub const CR2_RXDMAEN: u32 = 1 << 0;
    pub const CR2_TXDMAEN: u32 = 1 << 1;
    pub const CR2_SSOE: u32 = 1 << 2;
    pub const CR2_FRF: u32 = 1 << 4;
    pub const CR2_ERRIE: u32 = 1 << 5;
    pub const CR2_RXNEIE: u32 = 1 << 6;
    pub const CR2_TXEIE: u32 = 1 << 7;
    pub const SR_RXNE: u32 = 1 << 0;
    pub const SR_TXE: u32 = 1 << 1;
    pub const SR_UDR: u32 = 1 << 3;
    pub const SR_CRCERR: u32 = 1 << 4;
    pub const SR_MODF: u32 = 1 << 5;
    pub const SR_OVR: u32 = 1 << 6;
    pub const SR_BSY: u32 = 1 << 7;
    pub const SR_FRE: u32 = 1 << 8;
    pub const I2SCFGR_I2SMOD: u32 = 1 << 11;
    pub const CR1_BR_SHIFT: u32 = 3;
    pub const CR1_BR_MASK: u32 = 7 << CR1_BR_SHIFT;
    // RM0383 §20 and RM0008 §25, SPI register maps.
    pub const HALFWORD_WRITABLE: u32 = 0xffff;
    pub const CR2_WRITABLE: u32 = 0xf7;
    pub const I2SCFGR_WRITABLE: u32 = 0xfbf;
    pub const I2SPR_WRITABLE: u32 = 0x3ff;
}
use bit::*;
pub(crate) struct Disconnected;
impl SpiBus for Disconnected {
    fn exchange(&mut self, _: u16, _: u8) -> u16 {
        0
    }
}
/// A frame in MSB-first wire order, independent of the controller bit order.
pub trait SpiBus {
    /// A passive probe still needs the selected frame device at word completion.
    fn has_frame_device(&self) -> bool {
        false
    }

    fn pulse(&mut self) {}

    fn exchange(&mut self, mosi: u16, bits: u8) -> u16;
    fn exchange_wide(&mut self, wire: u32, bits: u8) -> u32 {
        let high = u32::from(self.exchange((wire >> 16) as u16, bits - 16)) << 16;
        high | u32::from(self.exchange(wire as u16, 16))
    }
}

impl SpiBus for mimop::components::spi_target::SpiPort {
    fn has_frame_device(&self) -> bool {
        !self.components().is_empty()
    }

    fn pulse(&mut self) {
        for i in 0..self.components().len() {
            if self.components()[i].selected {
                let target = self.component_mut(i).unwrap();
                target.select(false);
                target.select(true);
            }
        }
    }

    fn exchange(&mut self, mosi: u16, bits: u8) -> u16 {
        self.exchange(mosi, bits)
    }
}

/// Differences in register layout and buffer occupancy between SPI generations.
pub trait Generation: Copy {
    const FIFO: bool;
    fn pulse(_: u32, _: u32) -> bool {
        false
    }
    fn normalize_cr2(value: u32) -> u32 {
        value
    }
    fn cr2_mask(self) -> u32;
    fn i2s(self) -> bool;
    fn bits(cr1: u32, cr2: u32) -> u8;
    fn status(cr2: u32, tx: usize, rx: usize) -> u32;
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SpiV1Capabilities {
    pub i2s: bool,
    pub frf: bool,
}
impl SpiV1Capabilities {
    /// RM0008 §25.1, medium-density SPI1 and SPI2.
    pub const F103: Self = Self {
        i2s: false,
        frf: false,
    };
    /// RM0390 SPI implementation table.
    pub const F446_SPI4: Self = Self {
        i2s: false,
        frf: true,
    };
    /// F411 SPI1..5 and F446 SPI1..3.
    pub const I2S: Self = Self {
        i2s: true,
        frf: true,
    };
}

impl Generation for SpiV1Capabilities {
    const FIFO: bool = false;
    fn cr2_mask(self) -> u32 {
        if self.frf {
            CR2_WRITABLE
        } else {
            CR2_WRITABLE & !CR2_FRF
        }
    }
    fn i2s(self) -> bool {
        self.i2s
    }

    fn bits(cr1: u32, _: u32) -> u8 {
        if cr1 & CR1_DFF == 0 { 8 } else { 16 }
    }

    fn status(_: u32, tx: usize, rx: usize) -> u32 {
        (if tx == 0 { SR_TXE } else { 0 }) | (if rx != 0 { SR_RXNE } else { 0 })
    }
}

pub type Spi = Controller<SpiV1Capabilities>;
impl Spi {
    pub fn new() -> Self {
        Self::with_instance(SpiV1Capabilities::I2S)
    }
    pub fn with_instance(capabilities: SpiV1Capabilities) -> Self {
        Self::init(capabilities)
    }

    pub fn f103() -> Self {
        Self::with_instance(SpiV1Capabilities::F103)
    }
}

impl Default for Spi {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Frame {
    end: Tick,
    word: u16,
    bits: u8,
    lsb: bool,
}

// The first two tags retain the postcard representation of Option<Frame>.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
enum Shift {
    #[default]
    Idle,
    Spi(Frame),
    Audio(Box<audio::Audio>),
    Master(Box<edges::Master>),
    Slave(edges::Slave),
    Attached(Box<mimop::components::audio::AudioPort>),
    NssRelease(Tick),
    NssHigh(Tick),
    TiHold {
        until: Option<Tick>,
        pin: u8,
        level: bool,
    },
}
impl Shift {
    fn spi(&self) -> Option<&Frame> {
        if let Self::Spi(f) = self {
            Some(f)
        } else if let Self::Master(m) = self {
            Some(&m.frame)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum CrcPhase {
    Data,
    Check(u8),
    Restart,
    MismatchedHighByte,
}

impl CrcPhase {
    fn remaining(self) -> Option<u8> {
        match self {
            Self::Check(left) => Some(left),
            Self::MismatchedHighByte => Some(8),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Controller<I> {
    pub(crate) id: I,
    pub external: Option<Box<External>>,
    tx_crc: u32,
    rx_crc: u32,
    crc_phase: CrcPhase,
    cr1: u32,
    cr2: u32,
    crcpr: u32,
    i2scfgr: u32,
    i2spr: u32,
    errors: u32,
    ovr_dr_read: bool,
    modf_sr_read: bool,
    apb: u32,
    clock_enabled: bool,
    active: Shift,
    #[serde(skip)]
    pads: Option<edges::Pads>,
    // Byte queues preserve packing across access widths. V1 reserves both
    // bytes for a single DR value even in 8-bit mode.
    tx: engine::ByteFifo,
    rx: engine::ByteFifo,
}

impl<I: Generation> SpiBus for Controller<I> {
    fn exchange(&mut self, word: u16, bits: u8) -> u16 {
        self.slave_frame(word.into(), bits).unwrap_or(0) as u16
    }
    fn exchange_wide(&mut self, word: u32, bits: u8) -> u32 {
        self.slave_frame(word, bits).unwrap_or(0)
    }
}
impl<I: Generation> Controller<I> {
    pub(crate) fn init(id: I) -> Self {
        Self {
            id,
            external: None,
            tx_crc: 0,
            rx_crc: 0,
            crc_phase: CrcPhase::Data,
            cr1: 0,
            cr2: I::normalize_cr2(0),
            crcpr: 7,
            i2scfgr: 0,
            i2spr: if I::FIFO || !id.i2s() { 0 } else { 2 },
            errors: 0,
            ovr_dr_read: false,
            modf_sr_read: false,
            apb: 1,
            clock_enabled: true,
            active: Shift::Idle,
            pads: None,
            tx: engine::ByteFifo::default(),
            rx: engine::ByteFifo::default(),
        }
    }

    pub fn reset(&mut self) {
        let active = self.detached_audio();
        *self = Self {
            active,
            apb: self.apb,
            clock_enabled: self.clock_enabled,
            ..Self::init(self.id)
        }
    }

    pub fn writable_mask(&self, offset: u32) -> u32 {
        match offset {
            CR1 | DR | CRCPR => HALFWORD_WRITABLE,
            CR2 => self.id.cr2_mask(),
            SR => SR_CRCERR,
            I2SCFGR if self.id.i2s() => I2SCFGR_WRITABLE,
            I2SPR if self.id.i2s() => I2SPR_WRITABLE,
            _ => 0,
        }
    }

    #[inline(always)]
    fn status(&self) -> u32 {
        // Polling a single frame normally sees both queues empty until RXNE.
        if matches!(self.active, Shift::Spi(_)) && (self.tx.len() | self.rx.len()) == 0 {
            let busy = I::FIFO
                || self.cr1 & (CR1_MSTR | CR1_BIDIMODE | CR1_BIDIOE) != CR1_MSTR | CR1_BIDIMODE;
            return self.errors | SR_TXE | if busy { SR_BSY } else { 0 };
        }
        self.buffered_status()
    }

    fn buffered_status(&self) -> u32 {
        if let Shift::Audio(a) = &self.active {
            return self.errors | a.status(self.i2scfgr);
        }
        // A queued frame needs SPE, but an active frame drains even after an invalid
        // mid-frame disable (RM0383).
        let busy = if !I::FIFO
            && self.cr1 & (CR1_MSTR | CR1_BIDIMODE | CR1_BIDIOE) == CR1_MSTR | CR1_BIDIMODE
        {
            0
        } else if matches!(self.active, Shift::Slave(_))
            || self.active.spi().is_some()
            || (self.cr1 & (CR1_SPE | CR1_MSTR) == CR1_SPE | CR1_MSTR && !self.tx.is_empty())
        {
            SR_BSY
        } else {
            0
        };
        // Receive-only CRC bypasses the FIFO threshold and level counter.
        if self.single_rx_buffer() {
            return self.errors
                | busy
                | I::status(self.cr2, self.tx.len(), 0)
                | if self.rx.is_empty() { 0 } else { SR_RXNE };
        }
        self.errors | busy | I::status(self.cr2, self.tx.len(), self.rx.len())
    }

    /// An SR read can complete DR→SR overrun clearing or arm SR→CR1 mode-fault clearing.
    // Poll eligibility needs only the guard, without calculating the status bits.
    #[inline(always)]
    pub fn poll_status(&self) -> Option<u32> {
        (!self.ovr_dr_read && self.errors & (SR_MODF | SR_FRE | SR_UDR) == 0 && !self.modf_sr_read)
            .then(|| self.status())
    }

    pub fn irq_line(&self) -> bool {
        if self.cr2 & (CR2_ERRIE | CR2_TXEIE | CR2_RXNEIE) == 0 {
            return false;
        }
        let sr = self.status();
        (self.cr2 & CR2_TXEIE != 0 && sr & SR_TXE != 0)
            || (self.cr2 & CR2_RXNEIE != 0 && sr & SR_RXNE != 0)
            || (self.cr2 & CR2_ERRIE != 0 && self.errors != 0)
    }

    pub fn tx_dma_request(&self) -> bool {
        self.cr2 & CR2_TXDMAEN != 0 && self.status() & SR_TXE != 0
    }

    pub fn rx_dma_request(&self) -> bool {
        self.cr2 & CR2_RXDMAEN != 0 && self.status() & SR_RXNE != 0
    }

    pub fn dma_complete(&mut self, tx: bool) {
        if self.cr1 & CR1_CRCEN == 0 {
            return;
        }
        if tx && self.cr2 & CR2_TXDMAEN != 0 && !self.receiving_only() {
            self.cr1 |= CR1_CRCNEXT;
        } else if !tx && self.cr2 & CR2_RXDMAEN != 0 && self.receiving_only() {
            self.crc_phase = CrcPhase::Check(self.crc_width());
        }
    }

    pub fn unsupported(&self) -> Option<&'static str> {
        if self.i2s_selected() {
            self.audio_error()
        } else if self.cr1 & CR1_SPE != 0 && matches!(self.active, Shift::Attached(_)) {
            Some("SPI enabled on a controller reserved for an I2S endpoint")
        } else if I::FIFO
            && self.cr1 & (CR1_SPE | CR1_CRCEN) == CR1_SPE | CR1_CRCEN
            && !matches!(self.bits(), 8 | 16)
        {
            Some("SPI CRC requires 8 or 16 bit data")
        } else if self.cr1 & (CR1_SPE | CR1_CRCEN) == CR1_SPE | CR1_CRCEN && self.crcpr & 1 == 0 {
            Some("SPI even CRC polynomial")
        } else {
            None
        }
    }

    pub fn set_apb_divider(&mut self, div: u32, now: Tick) {
        self.apb = div.max(1);
        self.start(now);
    }

    pub fn set_clock_enabled(&mut self, enabled: bool, now: Tick) {
        self.clock_enabled = enabled;
        self.start(now);
    }

    #[inline]
    pub fn next_event(&self) -> Option<Tick> {
        if let Shift::Audio(a) = &self.active {
            return a.due;
        }
        if let Shift::Master(m) = &self.active {
            return Some(m.due);
        }
        if I::FIFO
            && let Shift::NssRelease(t) = self.active
        {
            return Some(t);
        }
        let active = match self.active {
            Shift::TiHold { until, .. } => until,
            _ => self.active.spi().map(|frame| frame.end),
        };
        if let Some(due) = self.external.as_ref().and_then(|e| e.due()) {
            Some(active.map_or(due, |t| t.min(due)))
        } else {
            active
        }
    }

    fn width(bits: u8) -> usize {
        if I::FIFO && bits <= 8 { 1 } else { 2 }
    }

    fn capacity() -> usize {
        if I::FIFO { 4 } else { 2 }
    }

    pub fn bits(&self) -> u8 {
        I::bits(self.cr1, self.cr2)
    }
    fn receiving_only(&self) -> bool {
        if self.cr1 & CR1_BIDIMODE != 0 {
            self.cr1 & CR1_BIDIOE == 0
        } else {
            self.cr1 & CR1_RXONLY != 0
        }
    }
    fn single_rx_buffer(&self) -> bool {
        I::FIFO && self.cr1 & CR1_CRCEN != 0 && self.receiving_only()
    }
    fn crc_width(&self) -> u8 {
        if self.cr1 & CR1_DFF != 0 { 16 } else { 8 }
    }
    fn outgoing(&mut self, bits: u8) -> u16 {
        if self.receiving_only() {
            0
        } else if let Some(left) = self.crc_phase.remaining() {
            (self.tx_crc >> left.saturating_sub(bits)) as u16
        } else {
            self.tx.pop_word(Self::width(bits)) as u16
        }
    }
    fn finish(&mut self, word: u16, response: u16, bits: u8) {
        let receive = self.cr1 & (CR1_BIDIMODE | CR1_BIDIOE) != CR1_BIDIMODE | CR1_BIDIOE;
        if self.cr1 & CR1_CRCEN != 0 {
            if let Some(left) = self.crc_phase.remaining() {
                let left = left.saturating_sub(bits);
                let mismatch = matches!(self.crc_phase, CrcPhase::MismatchedHighByte)
                    || receive
                        && engine::wire_order(self.rx_crc >> left, bits, false)
                            != u32::from(response);
                self.crc_phase = if left != 0 {
                    if mismatch {
                        CrcPhase::MismatchedHighByte
                    } else {
                        CrcPhase::Check(left)
                    }
                } else {
                    if mismatch {
                        self.errors |= SR_CRCERR;
                    }
                    if I::FIFO {
                        CrcPhase::Restart
                    } else {
                        CrcPhase::Data
                    }
                };
            } else {
                if matches!(self.crc_phase, CrcPhase::Restart) {
                    self.tx_crc = 0;
                    self.rx_crc = 0;
                    self.crc_phase = CrcPhase::Data;
                }
                let width = self.crc_width();
                let update = |state, data| {
                    crc(
                        state,
                        self.crcpr,
                        width,
                        data,
                        bits,
                        self.cr1 & CR1_LSBFIRST != 0,
                    )
                };
                if !self.receiving_only() {
                    self.tx_crc = update(self.tx_crc, word.into());
                }
                if receive {
                    self.rx_crc = update(self.rx_crc, response.into());
                }
                if self.cr1 & CR1_CRCNEXT != 0 && self.tx.is_empty() {
                    self.cr1 &= !CR1_CRCNEXT;
                    self.crc_phase = CrcPhase::Check(width);
                }
            }
        }
        if receive {
            let width = Self::width(bits);
            if self.rx.len() + width > Self::capacity()
                || self.single_rx_buffer() && !self.rx.is_empty()
            {
                self.errors |= SR_OVR;
                self.ovr_dr_read = false;
            } else {
                self.rx.push_word(response.into(), width);
            }
        }
    }

    pub fn slave_frame(&mut self, wire: u32, bits: u8) -> Option<u32> {
        if self.i2s_selected() {
            return None;
        }
        if self.clock_enabled
            && self.cr2 & (CR2_SSOE | CR2_FRF) == 0
            && self.cr1 & (CR1_MSTR | CR1_SPE | CR1_SSM) == CR1_MSTR | CR1_SPE
        {
            self.errors |= SR_MODF;
            self.cr1 &= !(CR1_SPE | CR1_MSTR);
            self.active = Shift::Idle;
            return None;
        }
        if !self.clock_enabled
            || self.cr1 & (CR1_MSTR | CR1_SPE) != CR1_SPE
            || self.cr2 & CR2_FRF == 0 && self.cr1 & (CR1_SSM | CR1_SSI) == CR1_SSM | CR1_SSI
            || self.unsupported().is_some()
        {
            return None;
        }
        if bits != self.bits() {
            if self.cr2 & CR2_FRF != 0 {
                self.errors |= SR_FRE;
            }
            return None;
        }
        let lsb = self.cr1 & CR1_LSBFIRST != 0;
        let drive =
            !self.receiving_only() && (!self.tx.is_empty() || self.crc_phase.remaining().is_some());
        let word = self.outgoing(bits);
        self.finish(word, engine::wire_order(wire, bits, lsb) as u16, bits);
        drive.then(|| engine::wire_order(word.into(), bits, lsb))
    }

    fn start(&mut self, now: Tick) {
        if let Shift::Audio(a) = &mut self.active {
            a.schedule(self.i2scfgr, self.i2spr, self.clock_enabled, now);
            return;
        }
        if I::FIFO
            && matches!(self.active, Shift::NssRelease(_) | Shift::NssHigh(_))
            && (!self.master_enabled() || self.cr2 & CR2_FRF != 0 || !I::pulse(self.cr1, self.cr2))
        {
            self.active = Shift::Idle;
        }
        if self.active.spi().is_some()
            || !self.clock_enabled
            || self.cr1 & (CR1_SPE | CR1_MSTR) != CR1_SPE | CR1_MSTR
            || self.unsupported().is_some()
            || self.tx.is_empty() && self.crc_phase.remaining().is_none() && !self.receiving_only()
        {
            return;
        }
        let bits = I::bits(self.cr1, self.cr2);
        let br = (self.cr1 & CR1_BR_MASK) >> CR1_BR_SHIFT;
        let clocks = if self.cr2 & CR2_FRF != 0 {
            bits + 1 + u8::from(bits <= 5 && !self.receiving_only())
        } else {
            bits
        };
        let duration = engine::frame_cycles(clocks, br) * u64::from(self.apb);
        let resume = match self.active {
            Shift::NssRelease(rise) => Some((0, rise)),
            Shift::NssHigh(earliest) if earliest > now => Some((2, earliest)),
            Shift::NssHigh(_) => Some((2, now)),
            _ => None,
        };
        self.active = Shift::Spi(Frame {
            end: Tick(now.0.saturating_add(duration)),
            bits,
            word: self.outgoing(bits),
            lsb: self.cr1 & CR1_LSBFIRST != 0,
        });
        if I::FIFO
            && let Some((edge, due)) = resume
        {
            self.resume_pulse(edge, due, now);
        } else if self.pads.is_some() {
            self.observe_frame();
        }
    }

    pub fn sync_wired(&mut self, now: Tick, slave: &mut Self) {
        if matches!(self.active, Shift::Master(_) | Shift::NssRelease(_)) {
            self.sync_edges(now, Some(slave), None::<&mut Disconnected>);
            return;
        }
        let ti = self.cr2 & CR2_FRF != 0;
        let peer_ti = slave.cr2 & CR2_FRF != 0;
        let selected =
            slave.cr1 & CR1_SSM != 0 || self.cr2 & CR2_SSOE != 0 && self.cr1 & CR1_SSM == 0;
        if ti && peer_ti
            || !ti && !peer_ti && selected && (self.cr1 ^ slave.cr1) & (CR1_CPOL | CR1_CPHA) == 0
        {
            self.sync(now, slave);
        } else {
            if peer_ti && self.active.spi().is_some_and(|f| f.end <= now) {
                slave.errors |= SR_FRE;
            }
            self.sync(now, &mut Disconnected);
        }
    }
    pub fn sync(&mut self, now: Tick, peer: &mut impl SpiBus) {
        if let Shift::Audio(a) = &mut self.active {
            a.sync(self.i2scfgr, self.i2spr, now, &mut self.errors, None);
            return;
        }
        if matches!(self.active, Shift::Master(_) | Shift::NssRelease(_)) {
            self.sync_edges(now, None, Some(peer));
        }
        if let Shift::TiHold { until, .. } = &mut self.active
            && until.is_some_and(|t| t <= now)
        {
            *until = None;
        }
        if self.external.is_some() {
            let mut external = self.external.take().unwrap();
            external.advance(now, |w, b, drain| {
                let old = self.cr1;
                if drain {
                    self.cr1 |= CR1_SPE;
                }
                let reply = self.slave_frame(w, b);
                if drain {
                    self.cr1 = old;
                }
                (reply, self.bits())
            });
            self.external = Some(external);
        }
        while self.active.spi().is_some_and(|f| f.end <= now) {
            let Shift::Spi(frame) = std::mem::take(&mut self.active) else {
                unreachable!()
            };
            let response = engine::exchange(peer, frame.word, frame.bits, frame.lsb);
            self.finish(frame.word, response, frame.bits);
            if self.cr2 & CR2_FRF != 0 || I::pulse(self.cr1, self.cr2) {
                peer.pulse();
            }
            if frame.end.0 == u64::MAX {
                break;
            }
            self.start(frame.end);
            if let Shift::Spi(next) = &mut self.active {
                let period = engine::frame_cycles(1, (self.cr1 & CR1_BR_MASK) >> CR1_BR_SHIFT)
                    * u64::from(self.apb);
                if self.cr2 & CR2_FRF != 0 {
                    // The previous LSB (or short-word dummy) carried the next sync.
                    next.end.0 = next.end.0.saturating_sub(period);
                } else if I::pulse(self.cr1, self.cr2) {
                    next.end.0 = next.end.0.saturating_add(2 * period);
                }
            }
        }
    }

    pub fn read(&mut self, offset: u32, now: Tick) -> u32 {
        self.read_lanes(offset, !0, now)
    }

    /// A byte access to FIFO DR consumes one byte, a wider access consumes two.
    pub fn read_lanes(&mut self, offset: u32, lanes: u32, _now: Tick) -> u32 {
        match offset {
            CR1 => self.cr1,
            CR2 => self.cr2,
            CRCPR => self.crcpr,
            TXCRCR => self.tx_crc,
            RXCRCR => self.rx_crc,
            I2SCFGR => self.i2scfgr,
            I2SPR => self.i2spr,
            SR => {
                if self.ovr_dr_read {
                    self.errors &= !SR_OVR;
                    self.ovr_dr_read = false;
                }
                self.modf_sr_read = self.errors & SR_MODF != 0;
                let sr = self.status();
                self.errors &= !(SR_FRE | SR_UDR);
                sr
            }
            DR if lanes & HALFWORD_WRITABLE != 0 => {
                self.ovr_dr_read = self.errors & SR_OVR != 0;
                if let Shift::Audio(a) = &mut self.active {
                    return if self.i2scfgr & 256 != 0 {
                        a.buffer.take().unwrap_or(0).into()
                    } else {
                        0
                    };
                }
                let width = if I::FIFO && lanes & HALFWORD_WRITABLE != HALFWORD_WRITABLE {
                    1
                } else {
                    2
                };
                let word = self.rx.pop_word(width);
                if width == 1 && lanes & 0xff == 0 {
                    word << 8
                } else {
                    word
                }
            }
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, lanes: u32, now: Tick) {
        let mask = self.writable_mask(offset);
        if lanes & mask == 0 {
            return;
        }
        let update = |old| merge(old, value, lanes, mask);
        match offset {
            CR1 => {
                if (self.cr1 ^ update(self.cr1)) & CR1_CRCEN != 0 {
                    self.tx_crc = 0;
                    self.rx_crc = 0;
                    self.crc_phase = CrcPhase::Data;
                }
                if self.cr1 & (CR1_SPE | CR1_MSTR) == CR1_SPE
                    && update(self.cr1) & CR1_SPE == 0
                    && let Some(host) = &mut self.external
                    && host.due().is_some()
                {
                    host.drain = true;
                }
                self.cr1 = update(self.cr1);
                if matches!(self.active, Shift::Slave(_))
                    && (self.cr1 & (CR1_SPE | CR1_MSTR) != CR1_SPE
                        || self.cr1 & (CR1_SSM | CR1_SSI) == CR1_SSM | CR1_SSI)
                {
                    self.active = Shift::Idle;
                }
                if self.modf_sr_read {
                    self.errors &= !SR_MODF;
                    self.modf_sr_read = false;
                }
                if self.cr2 & CR2_FRF == 0
                    && self.cr1 & (CR1_SSM | CR1_SSI | CR1_MSTR | CR1_SPE)
                        == (CR1_SSM | CR1_MSTR | CR1_SPE)
                {
                    self.errors |= SR_MODF;
                    self.cr1 &= !(CR1_MSTR | CR1_SPE);
                }
            }
            CR2 => self.cr2 = I::normalize_cr2(update(self.cr2)),
            SR => self.errors &= update(SR_CRCERR) | !SR_CRCERR,
            CRCPR => self.crcpr = update(self.crcpr),
            I2SCFGR => self.select_audio(update(self.i2scfgr)),
            I2SPR => self.i2spr = update(self.i2spr),
            DR if self.i2s_selected() => {
                if self.i2scfgr & 256 == 0
                    && let Shift::Audio(a) = &mut self.active
                    && a.buffer.is_none()
                {
                    a.buffer = Some(update(0) as u16);
                }
            }
            DR => {
                let mut word = update(0);
                let mut width = 2;
                if I::FIFO && lanes & HALFWORD_WRITABLE != HALFWORD_WRITABLE {
                    if lanes & 0xff == 0 {
                        word >>= 8;
                    }
                    width = Self::width(I::bits(self.cr1, self.cr2));
                }
                if self.tx.len() + width <= Self::capacity() {
                    self.tx.push_word(word, width);
                }
            }
            _ => {}
        }
        self.start(now);
    }
}

impl<I: Generation> mimop::state::RestoreState for Controller<I> {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.external.as_ref().is_some_and(|x| !x.valid()) {
            return Err(mimop::state::StateError::InvalidState(
                "SPI host transfer".into(),
            ));
        }
        let regs = [
            (CR1, self.cr1),
            (CR2, self.cr2),
            (CRCPR, self.crcpr),
            (I2SCFGR, self.i2scfgr),
            (I2SPR, self.i2spr),
        ];
        if self.apb == 0
            || !self.edges_valid()
            || matches!(&self.active,Shift::Attached(p) if !self.id.i2s() || !p.valid() || p.route().is_empty())
            || self.i2s_selected() != matches!(self.active, Shift::Audio(_))
            || matches!(&self.active,Shift::Audio(a) if !a.valid(self.i2scfgr))
            || self.cr2 != I::normalize_cr2(self.cr2)
            || self.errors & !(SR_MODF | SR_OVR | SR_CRCERR | SR_FRE | SR_UDR) != 0
            || matches!(self.crc_phase, CrcPhase::Check(n) if !matches!(n, 8 | 16))
            || matches!(self.crc_phase, CrcPhase::MismatchedHighByte)
                && (!I::FIFO || self.crc_width() != 16 || self.bits() != 8)
            || regs
                .iter()
                .any(|&(offset, value)| value & !self.writable_mask(offset) != 0)
            || [self.tx.len(), self.rx.len()]
                .into_iter()
                .any(|n| n > Self::capacity() || !I::FIFO && n == 1)
            || self.active.spi().is_some_and(|frame| {
                if I::FIFO {
                    !(4..=16).contains(&frame.bits)
                } else {
                    !matches!(frame.bits, 8 | 16)
                }
            })
        {
            return Err(mimop::state::StateError::InvalidState("SPI state".into()));
        }
        Ok(())
    }

    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ip::spi_v2::{SpiV2, SpiV2Capabilities};
    use mimop::state::{
        StateCodec, StateMeta, decode_state, encode_state_with, state_payload_bytes,
    };

    fn check_state<I: Generation + Serialize + serde::de::DeserializeOwned>(
        mut spi: Controller<I>,
        expected: &[u8],
    ) {
        spi.write(CR1, CR1_SPE | CR1_MSTR | CR1_LSBFIRST, !0, Tick(100));
        spi.write(DR, 0xabcd, !0, Tick(100));
        spi.write(DR, 0x1234, !0, Tick(101));
        spi.rx.push_word(0x7856, 2);
        spi.errors = SR_OVR | SR_MODF;
        assert!(spi.active.spi().is_some());

        let encode = |spi: &Controller<I>| {
            encode_state_with(
                StateMeta {
                    id: "spi",
                    variant: &[],
                    schema_version: 1,
                    firmware_fingerprint: None,
                },
                spi,
                StateCodec::Postcard,
            )
            .unwrap()
        };
        let bytes = encode(&spi);
        assert_eq!(state_payload_bytes(&bytes).unwrap(), expected);
        let (_, restored) = decode_state::<Controller<I>>(&bytes, "spi", 1).unwrap();
        assert_eq!(encode(&restored), bytes);
    }

    #[test]
    fn mid_frame_saved_bytes() {
        check_state(
            Spi::new(),
            &[
                1, 1, 0, 0, 0, 0, 196, 1, 0, 7, 0, 2, 96, 0, 0, 1, 1, 1, 116, 205, 215, 2, 8, 1, 2,
                52, 18, 2, 86, 120,
            ],
        );
        check_state(
            SpiV2::new(SpiV2Capabilities::BASIC),
            &[
                0, 0, 0, 0, 0, 196, 1, 128, 14, 7, 0, 0, 96, 0, 0, 1, 1, 1, 116, 205, 1, 8, 1, 3,
                171, 52, 18, 2, 86, 120,
            ],
        );
    }
}
