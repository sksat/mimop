//! F1/F4 I2C (RM0383 §18, RM0008 §26). Timing omits filter and synchronizer delays.
use super::i2c_line::{self, Line};
use crate::ip::merge;
use mimop::components::i2c_target::I2cPort;
use mimop::{
    state::{RestoreState, StateError},
    time::Tick,
};
use serde::{Deserialize, Serialize};

pub trait I2cBus {
    fn timing(&mut self, _now: Tick) {}
    fn stretched(&self) -> bool {
        false
    }
    fn defer_ack(&self) -> bool {
        false
    }
    fn stretch_cycles(&mut self) -> u32 {
        0
    }

    fn start(&mut self);
    fn address(&mut self, addr7: u8, read: bool) -> bool;
    fn write(&mut self, byte: u8) -> bool;
    fn read(&mut self) -> u8;
    fn master_ack(&mut self, ack: bool);
    fn stop(&mut self);
}
impl I2cBus for I2cPort {
    fn stretch_cycles(&mut self) -> u32 {
        self.stretch_cycles()
    }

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
    pub const CR1_SMBTYPE: u32 = 8;
    pub const CR1_ENARP: u32 = 16;
    pub const CR1_NOSTRETCH: u32 = 128;
    pub const CR1_ALERT: u32 = 8192;
    pub const SR2_DUALF: u32 = 128;
    pub const SR2_SMBHOST: u32 = 64;
    pub const SR2_SMBDEFAULT: u32 = 32;
    pub const SR2_GENCALL: u32 = 16;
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
    pub const SR1_EVENTS: u32 = SR1_SB | SR1_ADDR | SR1_BTF | SR1_ADD10 | SR1_STOPF;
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
    line: Line,
    last: u8,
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
            line: Line::default(),
            last: 0,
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
    fn dma_pec(&self) -> bool {
        self.cr1 & CR1_ENPEC != 0 && self.cr2 & (CR2_DMAEN | CR2_LAST) == CR2_DMAEN | CR2_LAST
    }
    pub fn dma_tx_complete(&mut self) {
        if self.dma_pec() {
            self.cr1 |= CR1_PEC;
        }
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.line.deadline(self.due)
    }
    fn schedule(&mut self, now: Tick) {
        if !self.enabled || self.cr1 & CR1_PE == 0 || self.due.is_some() {
            return;
        }
        if self.line.selected {
            return;
        }
        if self.phase.is_none() {
            self.phase = if let Some(byte) = self.tx.take() {
                self.sr1 |= SR1_TXE;
                Some(Send(byte))
            } else if self.sr2 & SR2_TRA != 0 && self.pec_requested() {
                self.cr1 &= !CR1_PEC;
                Some(Send(self.line.pec))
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
    pub fn sync(&mut self, now: Tick, peer: &mut impl I2cBus) {
        if self.line.has_host() {
            i2c_line::host(self, now, peer)
        }
        self.timing(now);
        while let Some(at) = self.due.filter(|t| *t <= now) {
            if peer.stretched() {
                self.due = now.0.checked_add(1).map(Tick);
                break;
            }
            self.due = None;
            match self.phase.take().unwrap() {
                Start => {
                    peer.start();
                    if self.sr2 & SR2_BUSY == 0 {
                        self.line.pec = 0
                    }
                    self.cr1 &= !CR1_PEC;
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
                    self.feed(address);
                    if peer.address(address >> 1, address & 1 != 0) {
                        if address & 0xf9 == 0xf0 {
                            self.sr1 |= SR1_ADD10;
                            continue;
                        }
                        self.sr1 |= SR1_ADDR;
                        if address & 1 == 0 {
                            self.sr2 |= SR2_TRA;
                        }
                    } else {
                        self.sr1 |= SR1_AF;
                    }
                }
                Send(byte) => {
                    let ack = peer.write(byte);
                    if peer.defer_ack() {
                        peer.timing(at);
                        self.phase = Some(Send(byte));
                        self.due = now.0.checked_add(1).map(Tick);
                        break;
                    }
                    self.feed(byte);
                    if self.line.low {
                        self.line.low = false;
                        if ack {
                            self.sr1 |= SR1_ADDR;
                            self.sr2 |= SR2_TRA
                        } else {
                            self.sr1 |= SR1_AF
                        }
                    } else if !ack {
                        self.sr1 |= SR1_AF;
                        self.tx = None;
                        self.sr1 &= !SR1_TXE;
                    } else if self.tx.is_none() && !self.pec_requested() {
                        self.sr1 |= SR1_BTF | SR1_TXE;
                    }
                }
                Receive(()) => {
                    let byte = peer.read();
                    let dma = self.cr2 & CR2_DMAEN != 0;
                    let last = dma && self.cr2 & CR2_LAST != 0 && self.dma_remaining == 1;
                    if last && self.dma_pec() {
                        self.cr1 |= CR1_PEC;
                    }
                    if dma {
                        self.dma_remaining = self.dma_remaining.saturating_sub(1);
                    }
                    // RM0383 §18.3.3: POS shifts the NACK to byte two even
                    // when firmware clears ACK immediately after ADDR.
                    let ack =
                        self.check(byte) && !last && (self.pos_first || self.cr1 & CR1_ACK != 0);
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
            peer.timing(at);
            self.timing(at);
            if let Some(d) = &mut self.due {
                d.0 =
                    d.0.saturating_add(u64::from(peer.stretch_cycles()) * u64::from(self.div));
            }
        }
    }
    pub fn read_status(&mut self) -> u32 {
        self.seen = self.sr1 & (SR1_SB | SR1_ADDR | SR1_STOPF | SR1_ADD10);
        self.sr1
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
            SR1 => self.read_status(),
            SR2 => {
                if self.seen & SR1_ADDR != 0 && self.sr1 & SR1_ADDR != 0 {
                    self.seen &= !SR1_ADDR;
                    self.sr1 &= !SR1_ADDR;
                    if self.sr2 & SR2_TRA != 0 {
                        self.sr1 |= SR1_TXE;
                    } else if self.sr2 & SR2_MSL != 0 {
                        self.receiving = true;
                        self.pos_first = self.cr1 & CR1_POS != 0;
                        self.schedule(now);
                    }
                }
                self.timing(now);
                self.sr2 | u32::from(self.line.pec) << 8
            }
            DR => {
                let byte = self.rx.take().unwrap_or_default();
                self.rx = self.second.take();
                self.sr1 &= !SR1_BTF;
                if self.rx.is_none() {
                    self.sr1 &= !SR1_RXNE;
                }
                self.schedule(now);
                self.timing(now);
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
                if self.seen & SR1_STOPF != 0 {
                    self.sr1 &= !SR1_STOPF;
                    self.seen &= !SR1_STOPF;
                }
                self.cr1 = update(self.cr1);
                if self.cr1 & CR1_SWRST != 0 {
                    self.reset();
                    self.cr1 = CR1_SWRST;
                    return;
                }
                if self.cr1 & CR1_PE == 0 {
                    self.line.clear();
                    self.cr1 &= !(CR1_START | CR1_STOP | CR1_ALERT | CR1_PEC | CR1_POS);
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
                    self.phase = Some(Address(byte));
                } else if self.seen & self.sr1 & SR1_ADD10 != 0 {
                    self.seen &= !SR1_ADD10;
                    self.sr1 &= !SR1_ADD10;
                    self.line.low = true;
                    self.phase = Some(Send(byte));
                } else if self.sr1 & SR1_TXE != 0 {
                    self.sr1 &= !(SR1_TXE | SR1_BTF);
                    self.tx = Some(byte);
                }
            }
            _ => {}
        }
        self.schedule(now);
        self.timing(now);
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
        None
    }
    fn feed(&mut self, b: u8) {
        if self.cr1 & CR1_ENPEC != 0 {
            self.line.feed(b)
        }
    }
    fn pec_requested(&self) -> bool {
        self.cr1 & (CR1_ENPEC | CR1_PEC) == CR1_ENPEC | CR1_PEC
    }
    fn check(&mut self, b: u8) -> bool {
        self.feed(b);
        if self.pec_requested() && !self.pos_first {
            self.cr1 &= !CR1_PEC;
            if self.line.pec != 0 {
                self.sr1 |= SR1_PECERR;
                return false;
            }
        }
        true
    }
    pub fn drives_smba(&self) -> bool {
        self.cr1 & (CR1_PE | CR1_SMBUS | CR1_SMBTYPE | CR1_ALERT) == CR1_PE | CR1_SMBUS | CR1_ALERT
    }
    pub fn smba(&mut self, low: bool) {
        let active = low
            && self.cr1 & (CR1_PE | CR1_SMBUS | CR1_SMBTYPE) == CR1_PE | CR1_SMBUS | CR1_SMBTYPE;
        if active && !self.line.alert_low {
            self.sr1 |= SR1_SMBALERT
        }
        self.line.alert_low = active;
    }
}
impl I2cBus for I2c {
    fn timing(&mut self, now: Tick) {
        let stretch = self.stretched();
        if !stretch {
            self.line.resume(now)
        }
        if self.cr1 & CR1_SMBUS == 0 || self.cr1 & CR1_PE == 0 {
            self.line.cancel_timer();
            return;
        }
        let master = self.sr2 & SR2_MSL != 0;
        let busy = self.sr2 & SR2_BUSY != 0;
        let ms = u64::from((self.cr2 & 63).max(1)) * 1000 * u64::from(self.div);
        if self.line.timer(
            now,
            busy,
            stretch || master && self.phase.is_none(),
            master,
            Some(ms * 25),
            Some(ms * if master { 10 } else { 25 }),
            false,
        ) {
            self.sr1 |= SR1_TIMEOUT;
            if master {
                self.phase = Some(Stop);
                self.due = None;
                self.tx = None;
                self.schedule(now)
            } else {
                self.line.selected = false;
                self.sr1 &= !(SR1_ADDR | SR1_TXE);
                self.line.resume(now)
            }
        }
    }
    fn start(&mut self) {
        if self.sr2 & SR2_BUSY == 0 {
            self.line.pec = 0
        }
        self.line.selected = false;
        self.line.low = false;
        if self.enabled && self.cr1 & CR1_PE != 0 {
            self.sr2 = SR2_BUSY;
            self.cr1 &= !CR1_PEC;
        }
    }
    fn address(&mut self, a: u8, r: bool) -> bool {
        if !self.enabled || self.cr1 & (CR1_PE | CR1_ACK) != CR1_PE | CR1_ACK {
            return false;
        }
        let byte = u32::from(a) << 1;
        let ten = self.oar1 & 0x8000 != 0;
        let flag = match a {
            0 if !r && self.cr1 & CR1_ENGC != 0 => SR2_GENCALL,
            8 if self.cr1 & (CR1_SMBUS | CR1_ENARP | CR1_SMBTYPE)
                == CR1_SMBUS | CR1_ENARP | CR1_SMBTYPE =>
            {
                SR2_SMBHOST
            }
            0x61 if self.cr1 & (CR1_SMBUS | CR1_ENARP) == CR1_SMBUS | CR1_ENARP => SR2_SMBDEFAULT,
            12 if r && self.drives_smba() => {
                self.sr1 |= SR1_SMBALERT;
                0
            }
            _ if ten && byte == 0xf0 | ((self.oar1 >> 7) & 6) => {
                if !r {
                    self.line.low = true;
                    self.feed(byte as u8);
                    return true;
                }
                if !self.line.ten {
                    return false;
                }
                0
            }
            _ if !ten && a != 0 && byte == self.oar1 & 0xfe => 0,
            _ if !ten && a != 0 && byte | 1 == self.oar2 => SR2_DUALF,
            _ => return false,
        };
        self.feed(byte as u8 | r as u8);
        self.sr2 = SR2_BUSY | flag | if r { SR2_TRA } else { 0 };
        self.sr1 |= SR1_ADDR;
        self.line.selected = true;
        if r && self.cr1 & CR1_NOSTRETCH != 0 {
            self.sr1 |= SR1_TXE
        }
        true
    }
    fn stretched(&self) -> bool {
        self.line.selected
            && self.cr1 & CR1_NOSTRETCH == 0
            && (self.sr1 & SR1_ADDR != 0
                || self.second.is_some()
                || self.sr2 & SR2_TRA != 0
                    && self.tx.is_none()
                    && !self.pec_requested()
                    && self.sr1 & SR1_AF == 0)
    }
    fn write(&mut self, b: u8) -> bool {
        if self.line.low {
            self.line.low = false;
            self.line.ten = b == self.oar1 as u8;
            if self.line.ten {
                self.feed(b);
                self.line.selected = true;
                self.sr1 |= SR1_ADDR;
            }
            return self.line.ten;
        }
        if !self.line.selected {
            return false;
        }
        if self.rx.is_none() {
            self.rx = Some(b);
            self.sr1 |= SR1_RXNE
        } else if self.cr1 & CR1_NOSTRETCH != 0 {
            self.sr1 |= SR1_OVR
        } else {
            self.second = Some(b);
            self.sr1 |= SR1_BTF
        }
        if self.dma_pec() && self.dma_remaining == 1 {
            self.cr1 |= CR1_PEC;
        }
        self.check(b) && self.cr1 & CR1_ACK != 0
    }
    fn read(&mut self) -> u8 {
        if !self.line.selected {
            return 255;
        }
        if let Some(b) = self.tx.take() {
            self.last = b
        } else if self.pec_requested() {
            self.last = self.line.pec;
            self.cr1 &= !CR1_PEC
        } else {
            self.sr1 |= SR1_OVR
        }
        self.feed(self.last);
        self.last
    }
    fn master_ack(&mut self, ack: bool) {
        if !self.line.selected {
            return;
        }
        if ack {
            if !self.pec_requested() {
                self.sr1 |= SR1_TXE;
                if self.cr1 & CR1_NOSTRETCH == 0 {
                    self.sr1 |= SR1_BTF;
                }
            }
        } else {
            self.line.selected = false;
            self.sr1 |= SR1_AF;
            self.sr1 &= !(SR1_BTF | SR1_TXE);
            self.tx = None
        }
    }
    fn stop(&mut self) {
        if self.line.selected && self.sr2 & SR2_TRA == 0 && self.cr1 & CR1_ACK != 0 {
            self.sr1 |= SR1_STOPF
        }
        self.sr2 = 0;
        self.line.ten = false;
        self.line.selected = false;
        self.line.low = false;
        self.cr1 &= !CR1_PEC;
    }
}
impl RestoreState for I2c {
    fn validate_restored(&self) -> Result<(), StateError> {
        self.line.validate()?;
        if self.div == 0
            || self.cr1 & CR1_PE == 0 && self.sr1 != 0
            || self.due.is_some() && self.phase.is_none()
            || self.second.is_some() && self.rx.is_none()
            || self.rx.is_some() != (self.sr1 & SR1_RXNE != 0)
            || self.oar1 & !self.writable_mask(OAR1) != 0
            || self.oar2 & !self.writable_mask(OAR2) != 0
            || self.fltr & !self.writable_mask(FLTR) != 0
            || self.trise & !self.writable_mask(TRISE) != 0
            || self.sr1 & !(SR1_EVENTS | SR1_ERRORS | SR1_RXNE | SR1_TXE) != 0
            || self.sr2 & !0xf7 != 0
            || self.seen & !(SR1_SB | SR1_ADDR | SR1_STOPF | SR1_ADD10) != 0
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
impl i2c_line::Endpoint for I2c {
    fn line(&mut self) -> &mut Line {
        &mut self.line
    }
    fn due(&mut self) -> &mut Option<Tick> {
        &mut self.due
    }
    fn drive(&self) -> Option<mimop::components::i2c_bus::Event> {
        self.phase.map(Phase::event)
    }
    fn read_ack(&self) -> bool {
        (self.pos_first || self.cr1 & CR1_ACK != 0)
            && !(self.cr2 & (CR2_DMAEN | CR2_LAST) == CR2_DMAEN | CR2_LAST
                && self.dma_remaining == 1)
    }
    fn lose(&mut self, error: bool) {
        self.phase = None;
        self.due = None;
        self.receiving = false;
        self.tx = None;
        self.sr1 = (self.sr1 & SR1_ERRORS) | if error { SR1_BERR } else { SR1_ARLO };
        self.sr2 = SR2_BUSY;
        self.cr1 &= !(CR1_START | CR1_STOP);
    }
    fn sync_port(&mut self, now: Tick, port: &mut impl I2cBus) {
        self.sync(now, port)
    }
}
impl<R> Phase<R> {
    pub(crate) fn event(self) -> mimop::components::i2c_bus::Event {
        use mimop::components::i2c_bus::Event;
        match self {
            Start => Event::Start,
            Address(a) => Event::Address(a >> 1, a & 1 != 0),
            Send(b) => Event::Write(b),
            Receive(_) => Event::Read,
            Stop => Event::Stop,
        }
    }
}
