//! SPI master (RM0383 §20, RM0008 §25) and common frame scheduler.
//! The SoC must sync at next_event and before every MMIO or clock change.
//! Exchange occurs at the last tick. SPE clear and RCC gating let the active
//! frame finish and hold queued data until re-enabled. CPOL/CPHA and NSS
//! signalling are stored only. GPIO selection belongs to the SoC.
use crate::merge;
use essiun_core::time::Tick;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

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
/// A frame in MSB-first wire order, independent of the controller bit order.
pub trait SpiPeer {
    fn exchange(&mut self, mosi: u16, bits: u8) -> u16;
}

impl SpiPeer for essiun_peripheral_ip::spi_device::SpiPort {
    fn exchange(&mut self, mosi: u16, bits: u8) -> u16 {
        self.exchange(mosi, bits)
    }
}

/// Differences in register layout and buffer occupancy between SPI generations.
pub trait Generation: Copy {
    const FIFO: bool;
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Controller<I> {
    pub(crate) id: I,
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
    active: Option<Frame>,
    // Byte queues preserve packing across access widths. V1 reserves both
    // bytes for a single DR value even in 8-bit mode.
    tx: VecDeque<u8>,
    rx: VecDeque<u8>,
}

impl<I: Generation> Controller<I> {
    pub(crate) fn init(id: I) -> Self {
        Self {
            id,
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
            active: None,
            tx: VecDeque::new(),
            rx: VecDeque::new(),
        }
    }

    pub fn reset(&mut self) {
        *self = Self {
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

    fn status(&self) -> u32 {
        // A queued frame needs SPE, but an active frame drains even after an invalid
        // mid-frame disable (RM0383).
        let busy = if self.active.is_some() || (self.cr1 & CR1_SPE != 0 && !self.tx.is_empty()) {
            SR_BSY
        } else {
            0
        };
        self.errors | busy | I::status(self.cr2, self.tx.len(), self.rx.len())
    }

    /// An SR read can complete DR→SR overrun clearing or arm SR→CR1 mode-fault clearing.
    pub fn poll_status(&self) -> Option<u32> {
        (!self.ovr_dr_read && self.errors & SR_MODF == 0 && !self.modf_sr_read)
            .then(|| self.status())
    }

    pub fn irq_line(&self) -> bool {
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

    pub fn unsupported(&self) -> Option<&'static str> {
        if self.i2scfgr & I2SCFGR_I2SMOD != 0 {
            Some("I2S")
        } else if self.cr1 & CR1_SPE == 0 {
            None
        } else if self.cr1 & CR1_MSTR == 0 {
            Some("SPI slave")
        } else if self.cr1 & (CR1_RXONLY | CR1_BIDIMODE) != 0 {
            Some("SPI half-duplex or receive-only")
        } else if self.cr2 & CR2_FRF != 0 {
            Some("SPI TI mode")
        } else if self.cr1 & CR1_CRCEN != 0 {
            Some("SPI CRC")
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

    pub fn next_event(&self) -> Option<Tick> {
        self.active.as_ref().map(|frame| frame.end)
    }

    fn width(bits: u8) -> usize {
        if I::FIFO && bits <= 8 { 1 } else { 2 }
    }

    fn capacity() -> usize {
        if I::FIFO { 4 } else { 2 }
    }

    fn start(&mut self, now: Tick) {
        if self.active.is_some()
            || !self.clock_enabled
            || self.cr1 & CR1_SPE == 0
            || self.unsupported().is_some()
            || self.tx.is_empty()
        {
            return;
        }
        let bits = I::bits(self.cr1, self.cr2);
        let br = (self.cr1 & CR1_BR_MASK) >> CR1_BR_SHIFT;
        let duration = engine::frame_cycles(bits, br) * u64::from(self.apb);
        self.active = Some(Frame {
            end: Tick(now.0.saturating_add(duration)),
            bits,
            word: engine::pop(&mut self.tx, Self::width(bits)) as u16,
            lsb: self.cr1 & CR1_LSBFIRST != 0,
        });
    }

    pub fn sync(&mut self, now: Tick, peer: &mut impl SpiPeer) {
        while self.next_event().is_some_and(|end| end <= now) {
            let frame = self.active.take().unwrap();
            let response = engine::exchange(peer, frame.word, frame.bits, frame.lsb);
            let width = Self::width(frame.bits);
            if self.rx.len() + width > Self::capacity() {
                self.errors |= SR_OVR;
                self.ovr_dr_read = false;
            } else {
                engine::push(&mut self.rx, u32::from(response), width);
            }
            self.start(frame.end);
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
            I2SCFGR => self.i2scfgr,
            I2SPR => self.i2spr,
            SR => {
                if self.ovr_dr_read {
                    self.errors &= !SR_OVR;
                    self.ovr_dr_read = false;
                }
                self.modf_sr_read = self.errors & SR_MODF != 0;
                self.status()
            }
            DR if lanes & HALFWORD_WRITABLE != 0 => {
                self.ovr_dr_read = self.errors & SR_OVR != 0;
                let width = if I::FIFO && lanes & HALFWORD_WRITABLE != HALFWORD_WRITABLE {
                    1
                } else {
                    2
                };
                let word = engine::pop(&mut self.rx, width);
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
                self.cr1 = update(self.cr1);
                if self.modf_sr_read {
                    self.errors &= !SR_MODF;
                    self.modf_sr_read = false;
                }
                if self.cr1 & (CR1_SSM | CR1_SSI | CR1_MSTR | CR1_SPE)
                    == (CR1_SSM | CR1_MSTR | CR1_SPE)
                {
                    self.errors |= SR_MODF;
                    self.cr1 &= !(CR1_MSTR | CR1_SPE);
                }
            }
            CR2 => self.cr2 = I::normalize_cr2(update(self.cr2)),
            CRCPR => self.crcpr = update(self.crcpr),
            I2SCFGR => self.i2scfgr = update(self.i2scfgr),
            I2SPR => self.i2spr = update(self.i2spr),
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
                    engine::push(&mut self.tx, word, width);
                }
            }
            _ => {}
        }
        self.start(now);
    }
}

impl<I: Generation> essiun_core::state::RestoreState for Controller<I> {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        let regs = [
            (CR1, self.cr1),
            (CR2, self.cr2),
            (CRCPR, self.crcpr),
            (I2SCFGR, self.i2scfgr),
            (I2SPR, self.i2spr),
        ];
        if self.apb == 0
            || self.cr2 != I::normalize_cr2(self.cr2)
            || self.errors & !(SR_MODF | SR_OVR) != 0
            || regs
                .iter()
                .any(|&(offset, value)| value & !self.writable_mask(offset) != 0)
            || [self.tx.len(), self.rx.len()]
                .into_iter()
                .any(|n| n > Self::capacity() || !I::FIFO && n == 1)
            || self.active.as_ref().is_some_and(|frame| {
                if I::FIFO {
                    !(4..=16).contains(&frame.bits)
                } else {
                    !matches!(frame.bits, 8 | 16)
                }
            })
        {
            return Err(essiun_core::state::StateError::InvalidState(
                "SPI state".into(),
            ));
        }
        Ok(())
    }

    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spi_v2::{SpiV2, SpiV2Capabilities};
    use essiun_core::state::{
        StateCodec, StateMeta, decode_state, encode_state_with, state_payload_bytes,
    };

    fn check_state<I: Generation + Serialize + serde::de::DeserializeOwned>(
        mut spi: Controller<I>,
        expected: &[u8],
    ) {
        spi.write(CR1, CR1_SPE | CR1_MSTR | CR1_LSBFIRST, !0, Tick(100));
        spi.write(DR, 0xabcd, !0, Tick(100));
        spi.write(DR, 0x1234, !0, Tick(101));
        spi.rx.extend([0x56, 0x78]);
        spi.errors = SR_OVR | SR_MODF;
        assert!(spi.active.is_some());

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
                1, 1, 196, 1, 0, 7, 0, 2, 96, 0, 0, 1, 1, 1, 116, 205, 215, 2, 8, 1, 2, 52, 18, 2,
                86, 120,
            ],
        );
        check_state(
            SpiV2::new(SpiV2Capabilities::BASIC),
            &[
                0, 196, 1, 128, 14, 7, 0, 0, 96, 0, 0, 1, 1, 1, 116, 205, 1, 8, 1, 3, 171, 52, 18,
                2, 86, 120,
            ],
        );
    }
}
