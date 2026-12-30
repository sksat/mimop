//! Single-master, seven-bit operation cannot raise STOPF or ADD10.
//! Bus errors (BERR) and arbitration loss (ARLO) are not modelled.
//! F1/F4 seven-bit master (RM0383 §18, RM0008 §26).
//! Byte timing omits filter and synchronization delays. The master waits for
//! address service, TX data or space in the two-byte RX buffer. Target clock
//! stretching is not modelled.
//! Call sync before each MMIO access and at next_event. CCR zero stalls
//! new bus phases. Gating lets the current phase finish, PE clear aborts.
use crate::ip::merge;
use mimop_core::{
    state::{RestoreState, StateError},
    time::Tick,
};
use mimop_peripheral_ip::i2c_device::I2cPort;
use serde::{Deserialize, Serialize};

pub trait I2cPeer {
    fn start(&mut self);
    fn address(&mut self, addr7: u8, read: bool) -> bool;
    fn write(&mut self, byte: u8) -> bool;
    fn read(&mut self) -> u8;
    fn master_ack(&mut self, ack: bool);
    fn stop(&mut self);
}
impl I2cPeer for I2cPort {
    fn start(&mut self) {
        self.start()
    }
    fn address(&mut self, address: u8, read: bool) -> bool {
        self.address(address, read)
    }
    fn write(&mut self, byte: u8) -> bool {
        self.write(byte)
    }
    fn read(&mut self) -> u8 {
        self.read()
    }
    fn master_ack(&mut self, ack: bool) {
        self.master_ack(ack)
    }
    fn stop(&mut self) {
        self.stop()
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) enum Phase<R = ()> {
    Start,
    Address(u8),
    Send(u8),
    Receive(R),
    Stop,
}
impl<R> Phase<R> {
    pub(crate) fn bits(self) -> u64 {
        match self {
            Self::Start | Self::Stop => 1,
            _ => 9,
        }
    }
}
use Phase::*;
pub mod reg {
    pub const CR1: u32 = 0;
    pub const CR2: u32 = 4;
    pub const OAR1: u32 = 8;
    pub const OAR2: u32 = 12;
    pub const DR: u32 = 16;
    pub const SR1: u32 = 20;
    pub const SR2: u32 = 24;
    pub const CCR: u32 = 28;
    pub const TRISE: u32 = 32;
    pub const FLTR: u32 = 36;
}
use reg::*;
pub mod bit {
    pub const CR1_PE: u32 = 1 << 0;
    pub const CR1_SMBUS: u32 = 1 << 1;
    pub const CR1_ENPEC: u32 = 1 << 5;
    pub const CR1_ENGC: u32 = 1 << 6;
    pub const CR1_START: u32 = 1 << 8;
    pub const CR1_STOP: u32 = 1 << 9;
    pub const CR1_ACK: u32 = 1 << 10;
    pub const CR1_POS: u32 = 1 << 11;
    pub const CR1_PEC: u32 = 1 << 12;
    pub const CR1_SWRST: u32 = 1 << 15;
    pub const CR2_ITERREN: u32 = 1 << 8;
    pub const CR2_ITEVTEN: u32 = 1 << 9;
    pub const CR2_ITBUFEN: u32 = 1 << 10;
    pub const CR2_DMAEN: u32 = 1 << 11;
    pub const CR2_LAST: u32 = 1 << 12;
    pub const SR1_SB: u32 = 1 << 0;
    pub const SR1_ADDR: u32 = 1 << 1;
    pub const SR1_BTF: u32 = 1 << 2;
    pub const SR1_ADD10: u32 = 1 << 3;
    pub const SR1_STOPF: u32 = 1 << 4;
    pub const SR1_RXNE: u32 = 1 << 6;
    pub const SR1_TXE: u32 = 1 << 7;
    pub const SR1_BERR: u32 = 1 << 8;
    pub const SR1_ARLO: u32 = 1 << 9;
    pub const SR1_AF: u32 = 1 << 10;
    pub const SR1_OVR: u32 = 1 << 11;
    pub const SR1_PECERR: u32 = 1 << 12;
    pub const SR1_TIMEOUT: u32 = 1 << 14;
    pub const SR1_SMBALERT: u32 = 1 << 15;
    pub const SR2_MSL: u32 = 1 << 0;
    pub const SR2_BUSY: u32 = 1 << 1;
    pub const SR2_TRA: u32 = 1 << 2;
    pub const CCR_DUTY: u32 = 1 << 14;
    pub const CCR_FS: u32 = 1 << 15;
    pub const DR_TEN_BIT_PREFIX: u8 = 0xf0;
    pub const DR_TEN_BIT_MASK: u8 = 0xf8;
    pub const CCR_COUNT_MASK: u32 = 0xfff;
    pub const SR1_EVENTS: u32 = SR1_SB | SR1_ADDR | SR1_BTF;
    pub const SR1_ERRORS: u32 =
        SR1_BERR | SR1_ARLO | SR1_AF | SR1_OVR | SR1_PECERR | SR1_TIMEOUT | SR1_SMBALERT;
    // RM0383 §18 and RM0008 §26, F4/F1 SVD field masks.
    pub const CR1_WRITABLE: u32 = 0xbffb;
    pub const CR2_WRITABLE: u32 = 0x1f3f;
    pub const OAR1_WRITABLE: u32 = 0x83ff;
    pub const DR_WRITABLE: u32 = 0xff;
    pub const OAR2_WRITABLE: u32 = 0xff;
    pub const SR1_WRITABLE: u32 = SR1_ERRORS;
    pub const CCR_WRITABLE: u32 = 0xcfff;
    pub const TRISE_WRITABLE: u32 = 63;
    pub const FLTR_WRITABLE: u32 = 31;
}
use bit::*;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct I2c {
    filter: bool,
    enabled: bool,
    div: u32,
    cr1: u32,
    cr2: u32,
    oar1: u32,
    oar2: u32,
    sr1: u32,
    sr2: u32,
    ccr: u32,
    trise: u32,
    fltr: u32,
    seen: u32,
    phase: Option<Phase>,
    due: Option<Tick>,
    tx: Option<u8>,
    rx: Option<u8>,
    second: Option<u8>,
    receiving: bool,
    pos_first: bool,
    dma_remaining: u32,
    ten_bit: bool,
}
impl I2c {
    /// Enable FLTR on instances that expose the register.
    pub fn new(filter: bool) -> Self {
        Self {
            filter,
            enabled: true,
            div: 1,
            cr1: 0,
            cr2: 0,
            oar1: 0,
            oar2: 0,
            sr1: 0,
            sr2: 0,
            ccr: 0,
            trise: 2,
            fltr: 0,
            seen: 0,
            phase: None,
            due: None,
            tx: None,
            rx: None,
            second: None,
            receiving: false,
            pos_first: false,
            dma_remaining: 0,
            ten_bit: false,
        }
    }
    pub fn reset(&mut self) {
        *self = Self {
            enabled: self.enabled,
            div: self.div,
            ..Self::new(self.filter)
        }
    }
    pub fn writable_mask(&self, offset: u32) -> u32 {
        match offset {
            CR1 => CR1_WRITABLE,
            CR2 => CR2_WRITABLE,
            OAR1 => OAR1_WRITABLE,
            OAR2 => OAR2_WRITABLE,
            DR => DR_WRITABLE,
            SR1 => SR1_WRITABLE,
            CCR => CCR_WRITABLE,
            TRISE => TRISE_WRITABLE,
            FLTR if self.filter => FLTR_WRITABLE,
            _ => 0,
        }
    }
    pub fn set_apb_divider(&mut self, div: u32, now: Tick) {
        self.div = div.max(1);
        self.schedule(now)
    }
    pub fn set_clock_enabled(&mut self, enabled: bool, now: Tick) {
        self.enabled = enabled;
        self.schedule(now)
    }
    pub fn dma_enabled(&self) -> bool {
        self.cr2 & CR2_DMAEN != 0
    }

    /// With DMAEN and LAST, supply RX NDTR before clearing ADDR and refresh
    /// it whenever NDTR changes. For each DMA service, read DR first, then
    /// pass the decremented NDTR before the next sync. ACK is decided at
    /// byte completion, so unread bytes count toward NDTR but have already
    /// been acknowledged on the wire.
    pub fn set_dma_remaining(&mut self, count: u32) {
        let buffered = u32::from(self.rx.is_some()) + u32::from(self.second.is_some());
        self.dma_remaining = count.saturating_sub(buffered);
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.due
    }
    fn schedule(&mut self, now: Tick) {
        if !self.enabled || self.cr1 & CR1_PE == 0 || self.due.is_some() {
            return;
        }
        if self.phase.is_none() {
            self.phase = if let Some(byte) = self.tx.take() {
                self.sr1 |= SR1_TXE;
                Some(Send(byte))
            } else if self.cr1 & CR1_STOP != 0 {
                Some(Stop)
            } else if self.cr1 & CR1_START != 0 {
                Some(Start)
            } else if self.receiving && self.second.is_none() {
                Some(Receive(()))
            } else {
                None
            };
        }
        if let Some(phase) = self.phase {
            let factor = match self.ccr & (CCR_FS | CCR_DUTY) {
                0 | CCR_DUTY => 2,
                CCR_FS => 3,
                _ => 25,
            };
            let bit = u64::from(self.ccr & CCR_COUNT_MASK) * factor * u64::from(self.div);
            if bit != 0 {
                self.due = now.0.checked_add(bit * phase.bits()).map(Tick);
            }
        }
    }
    pub fn sync(&mut self, now: Tick, peer: &mut impl I2cPeer) {
        while let Some(at) = self.due.filter(|t| *t <= now) {
            self.due = None;
            match self.phase.take().unwrap() {
                Start => {
                    peer.start();
                    self.sr2 = SR2_MSL | SR2_BUSY;
                    self.sr1 = (self.sr1 & (SR1_ERRORS | SR1_RXNE)) | SR1_SB;
                    if self.second.is_some() {
                        self.sr1 |= SR1_BTF;
                    }
                    self.seen = 0;
                    self.cr1 &= !CR1_START;
                    self.receiving = false;
                }
                Address(address) => {
                    if peer.address(address >> 1, address & 1 != 0) {
                        self.sr1 |= SR1_ADDR;
                        if address & 1 == 0 {
                            self.sr2 |= SR2_TRA;
                        }
                    } else {
                        self.sr1 |= SR1_AF;
                    }
                }
                Send(byte) => {
                    if !peer.write(byte) {
                        self.sr1 |= SR1_AF;
                        self.tx = None;
                        self.sr1 &= !SR1_TXE;
                    } else if self.tx.is_none() {
                        self.sr1 |= SR1_BTF | SR1_TXE;
                    }
                }
                Receive(()) => {
                    let byte = peer.read();
                    let dma = self.cr2 & CR2_DMAEN != 0;
                    let last = dma && self.cr2 & CR2_LAST != 0 && self.dma_remaining == 1;
                    if dma {
                        self.dma_remaining = self.dma_remaining.saturating_sub(1);
                    }
                    // RM0383 §18.3.3: POS shifts the NACK to byte two even
                    // when firmware clears ACK immediately after ADDR.
                    let ack = !last && (self.pos_first || self.cr1 & CR1_ACK != 0);
                    peer.master_ack(ack);
                    self.pos_first = false;
                    self.receiving = ack;
                    if self.rx.is_some() {
                        self.second = Some(byte);
                        self.sr1 |= SR1_BTF;
                    } else {
                        self.rx = Some(byte);
                    }
                    self.sr1 |= SR1_RXNE;
                }
                Stop => {
                    peer.stop();
                    self.sr2 = 0;
                    self.cr1 &= !CR1_STOP;
                    self.receiving = false;
                    self.sr1 &= SR1_ERRORS | SR1_RXNE;
                    if self.second.is_some() {
                        self.sr1 |= SR1_BTF;
                    }
                }
            }
            self.schedule(at);
        }
    }
    pub fn read(&mut self, offset: u32, now: Tick) -> u32 {
        match offset {
            CR1 => self.cr1,
            CR2 => self.cr2,
            OAR1 => self.oar1,
            OAR2 => self.oar2,
            CCR => self.ccr,
            TRISE => self.trise,
            FLTR => self.fltr,
            SR1 => {
                self.seen = self.sr1 & (SR1_SB | SR1_ADDR);
                self.sr1
            }
            SR2 => {
                if self.seen & SR1_ADDR != 0 && self.sr1 & SR1_ADDR != 0 {
                    self.seen &= !SR1_ADDR;
                    self.sr1 &= !SR1_ADDR;
                    if self.sr2 & SR2_TRA != 0 {
                        self.sr1 |= SR1_TXE;
                    } else {
                        self.receiving = true;
                        self.pos_first = self.cr1 & CR1_POS != 0;
                        self.schedule(now);
                    }
                }
                self.sr2
            }
            DR => {
                let byte = self.rx.take().unwrap_or_default();
                self.rx = self.second.take();
                self.sr1 &= !SR1_BTF;
                if self.rx.is_none() {
                    self.sr1 &= !SR1_RXNE;
                }
                self.schedule(now);
                byte.into()
            }
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32, now: Tick) {
        if self.cr1 & CR1_SWRST != 0 && offset != CR1 {
            return;
        }
        let mask = self.writable_mask(offset);
        let update = |old| merge(old, value, lanes, mask);
        match offset {
            CR1 => {
                self.cr1 = update(self.cr1);
                if self.cr1 & CR1_SWRST != 0 {
                    self.reset();
                    self.cr1 = CR1_SWRST;
                    return;
                }
                if self.cr1 & CR1_PE == 0 {
                    self.cr1 &= !(CR1_START | CR1_STOP);
                    self.sr1 = 0;
                    self.sr2 = 0;
                    self.seen = 0;
                    self.receiving = false;
                    self.rx = None;
                    self.second = None;
                    self.tx = None;
                    self.phase = None;
                    self.due = None;
                }
            }
            CR2 => self.cr2 = update(self.cr2),
            OAR1 => self.oar1 = update(self.oar1),
            OAR2 => self.oar2 = update(self.oar2),
            CCR => self.ccr = update(self.ccr),
            TRISE => self.trise = update(self.trise),
            FLTR => self.fltr = update(self.fltr),
            SR1 => self.sr1 &= update(self.sr1),
            DR if lanes & DR_WRITABLE != 0 => {
                let byte = value as u8;
                if self.seen & self.sr1 & SR1_SB != 0 {
                    self.seen &= !SR1_SB;
                    self.sr1 &= !SR1_SB;
                    if byte & DR_TEN_BIT_MASK == DR_TEN_BIT_PREFIX {
                        self.ten_bit = true;
                    } else {
                        self.phase = Some(Address(byte));
                    }
                } else if self.sr1 & SR1_TXE != 0 {
                    self.sr1 &= !(SR1_TXE | SR1_BTF);
                    self.tx = Some(byte);
                }
            }
            _ => {}
        }
        self.schedule(now);
    }
    pub fn tx_dma_request(&self) -> bool {
        self.enabled && self.cr2 & CR2_DMAEN != 0 && self.sr1 & SR1_TXE != 0
    }
    pub fn rx_dma_request(&self) -> bool {
        self.enabled && self.cr2 & CR2_DMAEN != 0 && self.sr1 & SR1_RXNE != 0
    }
    pub fn ev_irq_line(&self) -> bool {
        self.cr2 & CR2_ITEVTEN != 0
            && (self.sr1 & SR1_EVENTS != 0
                || self.cr2 & CR2_ITBUFEN != 0 && self.sr1 & (SR1_TXE | SR1_RXNE) != 0)
    }
    pub fn er_irq_line(&self) -> bool {
        self.cr2 & CR2_ITERREN != 0 && self.sr1 & SR1_ERRORS != 0
    }
    pub fn irq_line(&self) -> bool {
        self.ev_irq_line() || self.er_irq_line()
    }
    pub fn unsupported(&self) -> Option<&'static str> {
        if self.ten_bit {
            Some("I2C ten-bit address")
        } else if self.cr1 & (CR1_SMBUS | CR1_ENPEC | CR1_ENGC | CR1_PEC) != 0 {
            Some("I2C SMBus, general call or CR1_PEC")
        } else {
            None
        }
    }
}
impl RestoreState for I2c {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.div == 0
            || self.due.is_some() && self.phase.is_none()
            || self.second.is_some() && self.rx.is_none()
            || self.rx.is_some() != (self.sr1 & SR1_RXNE != 0)
            || self.oar1 & !self.writable_mask(OAR1) != 0
            || self.oar2 & !self.writable_mask(OAR2) != 0
            || self.fltr & !self.writable_mask(FLTR) != 0
            || self.trise & !self.writable_mask(TRISE) != 0
            || self.sr1 & !(SR1_EVENTS | SR1_ERRORS | SR1_RXNE | SR1_TXE) != 0
            || self.sr2 & !(SR2_MSL | SR2_BUSY | SR2_TRA) != 0
            || self.seen & !(SR1_SB | SR1_ADDR) != 0
            || self.ccr & !CCR_WRITABLE != 0
            || self.cr1 & !CR1_WRITABLE != 0
            || self.cr1 & CR1_SWRST != 0 && self.cr1 != CR1_SWRST
            || self.cr2 & !CR2_WRITABLE != 0
        {
            return Err(StateError::InvalidState("I2C state".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
