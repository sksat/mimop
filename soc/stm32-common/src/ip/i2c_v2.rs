//! G0/L4 seven-bit master (RM0444 §32, RM0351 §39).
//! TXDR can preload during a send. An empty TXDR or an unread RXDR before
//! the next ACK stretches SCL (RM0444 §32.4.9, RM0351 §39.4.9). Target
//! stretching, arbitration and bus errors are omitted.
//! Sync before MMIO and at next_event. Timing omits filter and synchronization
//! delays and rounds each bus phase up to whole HCLK ticks. Gating finishes
//! the current phase. Clearing PE aborts without synthesizing a peer STOP. TIMINGR=0
//! is a valid setting (two kernel cycles per bit), not a stall.
pub use crate::ip::i2c::I2cPeer;
use crate::ip::{i2c::Phase, merge};
use Phase::*;
use mimop_core::{
    state::{RestoreState, StateError},
    time::Tick,
};
use serde::{Deserialize, Serialize};
pub mod reg {
    pub const CR1: u32 = 0;
    pub const CR2: u32 = 4;
    pub const OAR1: u32 = 8;
    pub const OAR2: u32 = 12;
    pub const TIMINGR: u32 = 16;
    pub const TIMEOUTR: u32 = 20;
    pub const ISR: u32 = 24;
    pub const ICR: u32 = 28;
    pub const PECR: u32 = 32;
    pub const RXDR: u32 = 36;
    pub const TXDR: u32 = 40;
}
use reg::*;
pub mod bit {
    pub const CR1_PE: u32 = 1 << 0;
    pub const CR1_TXIE: u32 = 1 << 1;
    pub const CR1_RXIE: u32 = 1 << 2;
    pub const CR1_ADDRIE: u32 = 1 << 3;
    pub const CR1_NACKIE: u32 = 1 << 4;
    pub const CR1_STOPIE: u32 = 1 << 5;
    pub const CR1_TCIE: u32 = 1 << 6;
    pub const CR1_ERRIE: u32 = 1 << 7;
    pub const CR1_TXDMAEN: u32 = 1 << 14;
    pub const CR1_RXDMAEN: u32 = 1 << 15;
    pub const CR1_SBC: u32 = 1 << 16;
    pub const CR1_WUPEN: u32 = 1 << 18;
    pub const CR1_GCEN: u32 = 1 << 19;
    pub const CR1_SMBHEN: u32 = 1 << 20;
    pub const CR1_SMBDEN: u32 = 1 << 21;
    pub const CR1_PECEN: u32 = 1 << 23;
    pub const CR2_RD_WRN: u32 = 1 << 10;
    pub const CR2_ADD10: u32 = 1 << 11;
    pub const CR2_START: u32 = 1 << 13;
    pub const CR2_STOP: u32 = 1 << 14;
    pub const CR2_RELOAD: u32 = 1 << 24;
    pub const CR2_AUTOEND: u32 = 1 << 25;
    pub const ISR_TXE: u32 = 1 << 0;
    pub const ISR_TXIS: u32 = 1 << 1;
    pub const ISR_RXNE: u32 = 1 << 2;
    pub const ISR_ADDR: u32 = 1 << 3;
    pub const ISR_NACKF: u32 = 1 << 4;
    pub const ISR_STOPF: u32 = 1 << 5;
    pub const ISR_TC: u32 = 1 << 6;
    pub const ISR_TCR: u32 = 1 << 7;
    pub const ISR_BERR: u32 = 1 << 8;
    pub const ISR_ARLO: u32 = 1 << 9;
    pub const ISR_OVR: u32 = 1 << 10;
    pub const ISR_PECERR: u32 = 1 << 11;
    pub const ISR_TIMEOUT: u32 = 1 << 12;
    pub const ISR_ALERT: u32 = 1 << 13;
    pub const ISR_BUSY: u32 = 1 << 15;
    pub const ICR_ADDRCF: u32 = 1 << 3;
    pub const ICR_NACKCF: u32 = 1 << 4;
    pub const ICR_STOPCF: u32 = 1 << 5;
    pub const CR2_NBYTES_SHIFT: u32 = 16;
    pub const CR2_NBYTES_MASK: u32 = 0xff << CR2_NBYTES_SHIFT;
    pub const CR2_SADD7_MASK: u32 = 0xfe;
    pub const TIMINGR_SCLL_MASK: u32 = 0xff;
    pub const TIMINGR_SCLH_SHIFT: u32 = 8;
    pub const TIMINGR_SCLH_MASK: u32 = 0xff << TIMINGR_SCLH_SHIFT;
    pub const TIMINGR_PRESC_SHIFT: u32 = 28;
    pub const ISR_ERRORS: u32 =
        ISR_BERR | ISR_ARLO | ISR_OVR | ISR_PECERR | ISR_TIMEOUT | ISR_ALERT;
    pub const ISR_EVENTS: u32 = ISR_TXIS | ISR_RXNE | ISR_ADDR | ISR_NACKF | ISR_STOPF;
    // RM0444 §32 and RM0351 §39, G071/L476 SVD field masks.
    pub const CR1_WRITABLE: u32 = 0xffdfff;
    pub const CR2_WRITABLE: u32 = 0x7ffffff;
    pub const OAR1_WRITABLE: u32 = 0x87ff;
    pub const OAR2_WRITABLE: u32 = 0x87fe;
    pub const TIMINGR_WRITABLE: u32 = 0xf0ffffff;
    pub const TIMEOUTR_WRITABLE: u32 = 0x8fff9fff;
    pub const ISR_WRITABLE: u32 = 3;
    pub const ICR_WRITABLE: u32 = 0x3f38;
    pub const TXDR_WRITABLE: u32 = 255;
}
use bit::*;
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum Rx {
    Byte,
    Data,
    Held(u8),
    Ack,
    AckDelivered,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct I2cV2 {
    enabled: bool,
    div: u32,
    ratio: Option<(u32, u32)>,
    cr1: u32,
    cr2: u32,
    oar1: u32,
    oar2: u32,
    timing: u32,
    timeout: u32,
    isr: u32,
    rx: u8,
    tx: u8,
    remaining: u8,
    mode: u32,
    phase: Option<Phase<Rx>>,
    due: Option<Tick>,
    invalid_start: bool,
}
impl Default for I2cV2 {
    fn default() -> Self {
        Self {
            enabled: true,
            div: 1,
            ratio: None,
            cr1: 0,
            cr2: 0,
            oar1: 0,
            oar2: 0,
            timing: 0,
            timeout: 0,
            isr: ISR_TXE,
            rx: 0,
            tx: 0,
            remaining: 0,
            mode: 0,
            phase: None,
            due: None,
            invalid_start: false,
        }
    }
}
impl I2cV2 {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn reset(&mut self) {
        *self = Self {
            enabled: self.enabled,
            div: self.div,
            ratio: self.ratio,
            ..Self::default()
        }
    }
    pub fn writable_mask(&self, offset: u32) -> u32 {
        match offset {
            CR1 => CR1_WRITABLE,
            CR2 => CR2_WRITABLE,
            OAR1 => OAR1_WRITABLE,
            OAR2 => OAR2_WRITABLE,
            TIMINGR => TIMINGR_WRITABLE,
            TIMEOUTR => TIMEOUTR_WRITABLE,
            ISR => ISR_WRITABLE,
            ICR => ICR_WRITABLE,
            TXDR => TXDR_WRITABLE,
            _ => 0,
        }
    }
    /// HCLK ticks per PCLK cycle, clamped to one. Only subsequent PCLK-driven
    /// phases use this divider. An in-flight phase retains its deadline.
    pub fn set_apb_divider(&mut self, div: u32, _now: Tick) {
        self.div = div.max(1)
    }
    /// Supply HCLK and kernel frequencies in the same units. Either zero
    /// selects PCLK. Changes apply at the next phase boundary, leaving the
    /// current deadline intact. Sync to the change tick first.
    pub fn set_kernel_ratio(&mut self, hclk: u32, kernel: u32) {
        self.ratio = (hclk != 0 && kernel != 0).then_some((hclk, kernel));
    }
    pub fn kernel_ratio(&self) -> Option<(u32, u32)> {
        self.enabled.then_some(self.ratio.unwrap_or((self.div, 1)))
    }
    pub fn set_clock_enabled(&mut self, enabled: bool, now: Tick) {
        self.enabled = enabled;
        self.schedule(now)
    }
    /// Keep the remaining phase duration across a system clock stop.
    pub fn skip_gated_interval(&mut self, delta: u64) {
        if let Some(due) = &mut self.due {
            due.0 = due.0.saturating_add(delta);
        }
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.due
    }
    fn schedule(&mut self, now: Tick) {
        if !self.enabled || self.cr1 & CR1_PE == 0 || self.due.is_some() {
            return;
        }
        if let Some(phase) = self.phase {
            let bits = match phase {
                Receive(Rx::Data) => 8,
                Receive(Rx::Held(_)) => return,
                Receive(Rx::Ack | Rx::AckDelivered) => 1,
                _ => phase.bits(),
            };
            let (hclk, kernel) = self.ratio.unwrap_or((self.div, 1));
            let cycles = ((self.timing & TIMINGR_SCLL_MASK)
                + ((self.timing & TIMINGR_SCLH_MASK) >> TIMINGR_SCLH_SHIFT)
                + 2)
                * ((self.timing >> TIMINGR_PRESC_SHIFT) + 1);
            let ticks = (u64::from(cycles) * bits * u64::from(hclk)).div_ceil(u64::from(kernel));
            self.due = now.0.checked_add(ticks).map(Tick);
        }
    }
    fn load_count(&mut self) {
        self.mode = self.cr2 & (CR2_AUTOEND | CR2_RD_WRN | CR2_RELOAD);
        self.remaining = (self.cr2 >> CR2_NBYTES_SHIFT) as u8;
        self.isr &= !(ISR_TC | ISR_TCR | ISR_TXIS);
    }
    fn data_phase(&mut self) {
        if self.cr2 & CR2_STOP != 0 {
            self.phase = Some(Stop);
            return;
        }
        if self.remaining == 0 {
            if self.mode & CR2_RELOAD != 0 {
                self.isr |= ISR_TCR;
            } else if self.mode & CR2_AUTOEND != 0 {
                self.phase = Some(Stop);
            } else {
                self.isr |= ISR_TC;
            }
        } else if self.mode & CR2_RD_WRN != 0 {
            self.phase = Some(Receive(if self.isr & ISR_RXNE == 0 {
                Rx::Byte
            } else {
                Rx::Data
            }));
        } else if self.isr & ISR_TXE != 0 {
            self.isr |= ISR_TXIS;
        } else {
            self.isr |= ISR_TXE;
            if self.remaining > 1 {
                self.isr |= ISR_TXIS;
            }
            self.phase = Some(Send(self.tx));
        }
    }
    fn nack(&mut self) {
        self.isr |= ISR_NACKF | ISR_TXE;
        self.isr &= !ISR_TXIS;
        self.phase = Some(Stop);
    }
    pub fn sync(&mut self, now: Tick, peer: &mut impl I2cPeer) {
        while let Some(at) = self.due.filter(|t| *t <= now) {
            self.due = None;
            match self.phase.take().unwrap() {
                Start => {
                    peer.start();
                    self.isr |= ISR_BUSY;
                    self.phase = Some(Address(
                        ((self.cr2 & CR2_SADD7_MASK) | u32::from(self.mode & CR2_RD_WRN != 0))
                            as u8,
                    ));
                }
                Address(address) => {
                    self.cr2 &= !CR2_START;
                    if peer.address(address >> 1, address & 1 != 0) {
                        self.data_phase()
                    } else {
                        self.nack()
                    }
                }
                Send(byte) => {
                    if peer.write(byte) {
                        self.remaining -= 1;
                        self.data_phase()
                    } else {
                        self.nack()
                    }
                }
                Receive(Rx::Data) => {
                    let byte = peer.read();
                    self.phase = Some(Receive(if self.isr & ISR_RXNE != 0 {
                        Rx::Held(byte)
                    } else {
                        self.rx = byte;
                        Rx::Ack
                    }));
                }
                Receive(Rx::Held(_)) => unreachable!("SCL stretched until RXDR read"),
                Receive(rx @ (Rx::Byte | Rx::Ack | Rx::AckDelivered)) => {
                    if matches!(rx, Rx::Byte) {
                        self.rx = peer.read();
                    }
                    if !matches!(rx, Rx::AckDelivered) {
                        self.isr |= ISR_RXNE;
                    }
                    self.remaining -= 1;
                    peer.master_ack(self.remaining != 0 || self.mode & CR2_RELOAD != 0);
                    self.data_phase();
                }
                Stop => {
                    peer.stop();
                    self.cr2 &= !CR2_STOP;
                    self.isr = (self.isr & !(ISR_BUSY | ISR_TC | ISR_TCR | ISR_TXIS)) | ISR_STOPF;
                    self.remaining = 0;
                    if self.cr2 & CR2_START != 0 {
                        self.load_count();
                        self.phase = Some(Start);
                    }
                }
            }
            if self.cr2 & CR2_STOP != 0 && self.isr & ISR_BUSY != 0 {
                self.isr &= !(ISR_TXIS | ISR_TC | ISR_TCR);
                self.phase = Some(Stop);
            }
            self.schedule(at);
        }
    }
    pub fn isr(&self) -> u32 {
        self.isr
    }
    pub fn read(&mut self, offset: u32, now: Tick) -> u32 {
        match offset {
            CR1 => self.cr1,
            CR2 => self.cr2,
            OAR1 => self.oar1,
            OAR2 => self.oar2,
            TIMINGR => self.timing,
            TIMEOUTR => self.timeout,
            ISR => self.isr,
            RXDR => {
                let byte = self.rx;
                if let Some(Receive(Rx::Held(next))) = self.phase {
                    self.rx = next;
                    self.phase = Some(Receive(Rx::AckDelivered));
                    self.schedule(now);
                } else {
                    self.isr &= !ISR_RXNE;
                }
                byte.into()
            }
            TXDR => self.tx.into(),
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32, now: Tick) {
        let mask = self.writable_mask(offset);
        let update = |old| merge(old, value, lanes, mask);
        match offset {
            CR1 => {
                self.cr1 = update(self.cr1);
                if self.cr1 & CR1_PE == 0 {
                    self.phase = None;
                    self.due = None;
                    self.isr = ISR_TXE;
                    self.remaining = 0;
                    self.cr2 &= !(CR2_START | CR2_STOP);
                }
            }
            CR2 => {
                self.cr2 = update(self.cr2);
                if value & lanes & CR2_START != 0 {
                    if self.cr1 & CR1_PE == 0 {
                        self.invalid_start = true;
                    } else if self.phase.is_none() {
                        self.load_count();
                        self.phase = Some(Start);
                    }
                } else if self.cr2 & CR2_STOP != 0
                    && self.isr & ISR_BUSY != 0
                    && self.phase.is_none()
                {
                    self.isr &= !(ISR_TXIS | ISR_TC | ISR_TCR);
                    self.phase = Some(Stop);
                } else if self.isr & ISR_TCR != 0 && self.cr2 & CR2_NBYTES_MASK != 0 {
                    self.load_count();
                    self.data_phase();
                }
            }
            OAR1 => self.oar1 = update(self.oar1),
            OAR2 => self.oar2 = update(self.oar2),
            TIMINGR => self.timing = update(self.timing),
            // RM0433 I2C_TIMEOUTR: peers never stretch SCL, so neither low
            // timeout A nor cumulative stretch timeout B (TEXTEN) can expire.
            // Bus-idle timing (TIDLE=1) is not simulated.
            TIMEOUTR => self.timeout = update(self.timeout),
            ICR => self.isr &= !update(0),
            ISR => {
                if update(0) & ISR_TXE != 0 {
                    self.isr |= ISR_TXE;
                }
            }
            TXDR if lanes & TXDR_WRITABLE != 0 => {
                self.tx = value as u8;
                self.isr &= !ISR_TXE;
                if self.isr & ISR_TXIS != 0 {
                    self.isr &= !ISR_TXIS;
                    if self.phase.is_none() {
                        self.data_phase();
                    }
                }
            }
            _ => {}
        }
        self.schedule(now)
    }
    pub fn tx_dma_request(&self) -> bool {
        self.enabled && self.cr1 & CR1_TXDMAEN != 0 && self.isr & ISR_TXIS != 0
    }
    pub fn rx_dma_request(&self) -> bool {
        self.enabled && self.cr1 & CR1_RXDMAEN != 0 && self.isr & ISR_RXNE != 0
    }
    pub fn ev_irq_line(&self) -> bool {
        self.cr1 & self.isr & ISR_EVENTS != 0
            || self.cr1 & CR1_TCIE != 0 && self.isr & (ISR_TC | ISR_TCR) != 0
    }
    pub fn er_irq_line(&self) -> bool {
        self.cr1 & CR1_ERRIE != 0 && self.isr & ISR_ERRORS != 0
    }
    pub fn irq_line(&self) -> bool {
        self.ev_irq_line() || self.er_irq_line()
    }
    pub fn unsupported(&self) -> Option<&'static str> {
        // SMBHEN only matches the host address as a slave. There is no external master.
        if self.invalid_start {
            Some("I2C START without CR1_PE")
        } else if self.cr2 & CR2_ADD10 != 0 {
            Some("I2C ten-bit address")
        } else if self.cr1 & (CR1_SBC | CR1_GCEN | CR1_SMBDEN | CR1_PECEN) != 0 {
            Some("I2C slave, general call, SMBus or PEC")
        } else {
            None
        }
    }
}
impl RestoreState for I2cV2 {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.div == 0
            || matches!(self.ratio, Some((0, _) | (_, 0)))
            || self.due.is_some() && self.phase.is_none()
            || matches!(self.phase, Some(Send(_) | Receive(_))) && self.remaining == 0
            || matches!(self.phase, Some(Receive(_))) && self.mode & CR2_RD_WRN == 0
            || matches!(self.phase, Some(Receive(Rx::Held(_))))
                && (self.due.is_some() || self.isr & ISR_RXNE == 0)
            || self.oar1 & !self.writable_mask(OAR1) != 0
            || self.oar2 & !self.writable_mask(OAR2) != 0
            || self.timing & !self.writable_mask(TIMINGR) != 0
            || self.timeout & !self.writable_mask(TIMEOUTR) != 0
            || self.mode & !(CR2_AUTOEND | CR2_RD_WRN | CR2_RELOAD) != 0
            || self.isr & !(ISR_EVENTS | ISR_ERRORS | ISR_BUSY | ISR_TXE | ISR_TC | ISR_TCR) != 0
            || self.cr1 & !CR1_WRITABLE != 0
            || self.cr2 & !CR2_WRITABLE != 0
        {
            return Err(StateError::InvalidState("I2C v2 state".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
