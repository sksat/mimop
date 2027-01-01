//! One FDCAN controller: protocol engine, registers, counters and interrupts.
use super::{
    HOST, OWN, RAM_WORDS,
    rx::Rx,
    tt::{self, Grant, Tt},
    tx::{Tx, identifier},
};
use mimop::can::*;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub(super) type Ram = [u32; RAM_WORDS];

/// FDCAN_CCCR.
pub(super) mod cc {
    pub const INIT: u32 = 1;
    pub const CCE: u32 = 1 << 1;
    pub const ASM: u32 = 1 << 2;
    pub const CSA: u32 = 1 << 3;
    pub const CSR: u32 = 1 << 4;
    pub const MON: u32 = 1 << 5;
    pub const DAR: u32 = 1 << 6;
    pub const TEST: u32 = 1 << 7;
    pub const FDOE: u32 = 1 << 8;
    pub const BRSE: u32 = 1 << 9;
    pub const PXHD: u32 = 1 << 12;
    pub const EFBI: u32 = 1 << 13;
    pub const TXP: u32 = 1 << 14;
    pub const NISO: u32 = 1 << 15;
}
/// FDCAN_IR.
pub(super) mod ir {
    pub const HPM: u32 = 1 << 8;
    pub const TC: u32 = 1 << 9;
    pub const TCF: u32 = 1 << 10;
    pub const TFE: u32 = 1 << 11;
    pub const TEF: u32 = 12;
    pub const TSW: u32 = 1 << 16;
    pub const TOO: u32 = 1 << 18;
    pub const DRX: u32 = 1 << 19;
    pub const ELO: u32 = 1 << 22;
    pub const EP: u32 = 1 << 23;
    pub const EW: u32 = 1 << 24;
    pub const BO: u32 = 1 << 25;
    pub const PEA: u32 = 1 << 27;
    pub const PED: u32 = 1 << 28;
    pub const ARA: u32 = 1 << 29;
    pub const ALL: u32 = 0x3fcf_ffff;
}
/// FDCAN_PSR.
mod ps {
    pub const RESI: u32 = 1 << 11;
    pub const RBRS: u32 = 1 << 12;
    pub const REDL: u32 = 1 << 13;
    pub const PXE: u32 = 1 << 14;
}

/// FIFO with its indices outside the message RAM.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub(super) struct Ring {
    pub get: u32,
    pub put: u32,
    pub level: u32,
    pub lost: bool,
    /// The last value written to the acknowledge register.
    pub acknowledged: u32,
}
impl Ring {
    pub fn push(&mut self, size: u32) -> u32 {
        let at = self.put;
        self.put = (at + 1) % size;
        self.level += 1;
        at
    }
    /// RM0433 §56.4.4. The get index follows the acknowledged element.
    pub fn acknowledge(&mut self, index: u32, size: u32) {
        self.acknowledged = index;
        if index < size {
            self.get = (index + 1) % size;
            self.level = (self.put + size - self.get) % size;
        }
    }
    pub fn valid(&self, size: u32) -> bool {
        self.level <= size && (size == 0 || self.get < size && self.put < size)
    }
}

/// What the controller sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Order {
    Buffer {
        index: usize,
        keep: bool,
    },
    /// The reference message, which needs no buffer. RM0433 §56.4.15.
    Reference,
}

/// The frame on the bus. `edges` holds the end and the level of each bit.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Flight {
    start: u64,
    end: u64,
    edges: Vec<(u64, bool)>,
    /// What the controller sends in this frame, also if it has lost the arbitration.
    order: Option<Order>,
    sending: bool,
}
impl Flight {
    fn bits(&self, now: u64) -> u64 {
        self.edges.partition_point(|&(end, _)| end <= now) as u64
    }
}

/// Counts CAN bit times. Bits of the data phase count as well, so the counter runs faster
/// during a frame with bit rate switching (RM0433 §56.4.1, timeout counter).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Bits {
    at: u64,
    count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Cell {
    pub cccr: u32,
    nbtp: u32,
    dbtp: u32,
    test: u32,
    rwd: u32,
    tscc: u32,
    tocc: u32,
    tdcr: u32,
    pub ir: u32,
    ie: u32,
    ils: u32,
    ile: u32,
    pub rx: Rx,
    pub tx: Tx,
    tec: u32,
    rec: u32,
    cel: u32,
    lec: u32,
    dlec: u32,
    psr: u32,
    tdcv: u32,
    off: bool,
    /// Kernel cycles per time quantum, set by the clock calibration unit.
    quantum: Option<(u64, u64)>,
    /// The calibration unit keeps the controller in restricted operation.
    held: bool,
    bits: Bits,
    /// The count at which the timestamp counter was zero, and at which it wraps next.
    stamp: (u64, u64),
    pub external_stamp: u16,
    /// The count at which the timeout counter reaches zero while it runs, or its value.
    timeout: Result<u64, u32>,
    /// The end of eleven recessive bits that let the controller take part in traffic.
    sync: Option<u64>,
    /// The bus is busy until then with a frame that the controller does not follow.
    foreign: u64,
    pub resume: u64,
    flight: Option<Flight>,
    now: u64,
    pub pins: bool,
    pub host_ack: bool,
    pub wire: CanBus,
    pub external: bool,
    pub log: VecDeque<Event>,
    /// The last received frame went to a dedicated Rx buffer.
    pub buffered: bool,
    /// The time-triggered part, which only FDCAN1 has.
    pub tt: Option<Box<Tt>>,
}
impl Default for Cell {
    fn default() -> Self {
        let mut wire = CanBus::default();
        wire.attach(Timing::new(1), false);
        wire.attach(Timing::new(1), true);
        Self {
            cccr: 1,
            nbtp: 0x0600_0a03,
            dbtp: 0xa33,
            test: 0,
            rwd: 0,
            tscc: 0,
            tocc: 0xffff_0000,
            tdcr: 0,
            ir: 0,
            ie: 0,
            ils: 0,
            ile: 0,
            rx: Rx::default(),
            tx: Tx::default(),
            tec: 0,
            rec: 0,
            cel: 0,
            lec: 7,
            dlec: 7,
            psr: 0,
            tdcv: 0,
            off: false,
            quantum: Some((1, 1)),
            held: false,
            bits: Bits::default(),
            stamp: (0, 0x10000),
            external_stamp: 0,
            timeout: Err(0xffff),
            sync: None,
            foreign: 0,
            resume: 0,
            flight: None,
            now: 0,
            pins: false,
            host_ack: false,
            wire,
            external: false,
            log: VecDeque::new(),
            buffered: false,
            tt: None,
        }
    }
}

impl Cell {
    pub fn time_triggered() -> Self {
        Self {
            tt: Some(Box::default()),
            ..Self::default()
        }
    }
    pub fn valid(&self) -> bool {
        self.wire.valid(2)
            && self.log.len() <= 256
            && self.tec <= 263
            && self.rec <= 255
            && self.quantum.is_none_or(|(n, d)| n > 0 && d > 0)
            && self.rx.valid()
            && self.tx.valid()
            && self.tt.as_ref().is_none_or(|t| t.valid())
            && self
                .flight
                .as_ref()
                .is_none_or(|f| f.start <= f.end && f.edges.len() <= MAX_BITS as usize)
    }
    pub fn reset(&mut self) {
        *self = Self {
            pins: self.pins,
            external: self.external,
            host_ack: self.host_ack,
            external_stamp: self.external_stamp,
            now: self.now,
            bits: Bits {
                at: self.now,
                count: 0,
            },
            tt: self.tt.as_ref().map(|_| Box::default()),
            log: std::mem::take(&mut self.log),
            ..Self::default()
        };
        let now = self.now;
        if let Some(tt) = &mut self.tt {
            tt.set_quantum(now, self.quantum)
        }
    }

    pub fn stamps_externally(&self) -> bool {
        self.tscc & 3 == 2
    }
    pub fn configurable(&self) -> bool {
        self.cccr & (cc::INIT | cc::CCE) == cc::INIT | cc::CCE
    }
    pub fn started(&self) -> bool {
        self.cccr & cc::INIT == 0
    }
    pub fn silent(&self) -> bool {
        self.cccr & cc::MON != 0
    }
    pub fn loopback(&self) -> bool {
        self.test & 16 != 0
    }
    /// Restricted operation acknowledges frames but sends neither frames nor error flags.
    fn restricted(&self) -> bool {
        self.cccr & cc::ASM != 0
    }
    pub fn timed(&self) -> bool {
        self.quantum.is_some()
    }
    /// The controller takes part in bus traffic.
    pub fn active(&self) -> bool {
        self.started() && self.sync.is_none() && self.timed()
    }
    /// The controller does not send dominant error flags.
    pub fn quiet(&self) -> bool {
        self.tec.max(self.rec) >= 128 || self.restricted()
    }
    fn private_wire(&self) -> bool {
        !self.external || !self.pins || self.loopback() && self.silent()
    }

    fn cycles(&self, quanta: u32) -> u64 {
        let (n, d) = self.quantum.unwrap_or((1, 1));
        ((u64::from(quanta) * n + d / 2) / d).max(1)
    }
    pub fn timing(&self) -> Timing {
        let r = self.nbtp;
        let q = (r >> 16 & 511) + 1;
        let first = 2 + (r >> 8 & 255);
        Timing {
            bit: self.cycles(q * (first + 1 + (r & 127))),
            sample: self.cycles(q * first),
            sjw: self.cycles(q * ((r >> 25) + 1)),
            delay: 0,
        }
    }
    pub fn fd(&self) -> Option<Fd> {
        if self.cccr & cc::FDOE == 0 {
            return None;
        }
        let r = self.dbtp;
        let q = (r >> 16 & 31) + 1;
        let first = 2 + (r >> 8 & 31);
        Some(Fd {
            data: Timing {
                bit: self.cycles(q * (first + 1 + (r >> 4 & 15))),
                sample: self.cycles(q * first),
                sjw: self.cycles(q * ((r & 15) + 1)),
                delay: 0,
            },
            iso: self.cccr & cc::NISO == 0,
            exceptions: self.cccr & cc::PXHD == 0,
        })
    }
    pub fn set_quantum(&mut self, now: u64, quantum: Option<(u64, u64)>, held: Option<bool>) {
        if self.quantum != quantum {
            self.settle(now);
            self.anchor(now);
            self.quantum = quantum;
            if let Some(tt) = &mut self.tt {
                tt.set_quantum(now, quantum)
            }
        }
        // The calibration unit also drives CCCR.ASM.
        let held = held.unwrap_or(false);
        if self.held != held {
            self.held = held;
            self.cccr = self.cccr & !cc::ASM | if held { cc::ASM } else { 0 };
        }
        self.join(now);
    }

    fn count(&self, now: u64) -> u64 {
        let (from, before) = match &self.flight {
            Some(f) if now < f.end => return self.bits.count + f.bits(now),
            Some(f) => (f.end, f.edges.len() as u64),
            None => (self.bits.at, 0),
        };
        let idle = if self.started() && self.timed() {
            now.saturating_sub(from) / self.timing().bit
        } else {
            0
        };
        self.bits.count + before + idle
    }
    /// When the bit counter reaches `count`. During a frame, later counts are not known yet.
    fn when(&self, count: u64) -> Option<u64> {
        if !self.started() || !self.timed() {
            return None;
        }
        let bits = count.saturating_sub(self.bits.count);
        match &self.flight {
            Some(f) => f
                .edges
                .get((bits as usize).saturating_sub(1))
                .map(|&(end, _)| end),
            None => Some(self.bits.at + bits * self.timing().bit),
        }
    }
    fn anchor(&mut self, now: u64) {
        self.bits = Bits {
            at: now,
            count: self.count(now),
        };
    }
    fn prescaler(&self) -> u64 {
        u64::from(self.tscc >> 16 & 15) + 1
    }
    pub fn timestamp(&self, now: u64) -> u32 {
        match self.tscc & 3 {
            1 => ((self.count(now) - self.stamp.0) / self.prescaler()) as u32 & 0xffff,
            2 => self.external_stamp.into(),
            _ => 0,
        }
    }
    fn restart_stamp(&mut self, now: u64) {
        let count = self.count(now);
        self.stamp = (count, count + 0x10000 * self.prescaler());
    }
    fn top(&self) -> u32 {
        self.tocc >> 16
    }
    fn timeout_value(&self, now: u64) -> u32 {
        match self.timeout {
            Ok(zero) => zero
                .saturating_sub(self.count(now))
                .div_ceil(self.prescaler()) as u32,
            Err(value) => value,
        }
    }
    /// Start, stop or preset the timeout counter for the current state of its FIFO.
    fn control_timeout(&mut self, now: u64, preset: bool) {
        let level = match self.tocc >> 1 & 3 {
            0 => None,
            1 => Some(self.tx.events.level),
            n => Some(self.rx.fifos[n as usize - 2].level),
        };
        let value = if preset || level == Some(0) {
            self.top()
        } else {
            self.timeout_value(now)
        };
        let run = self.tocc & 1 != 0 && self.started() && level != Some(0);
        let expired = level.is_some() && value == 0 && !preset;
        self.timeout = if run && !expired {
            Ok(self.count(now) + u64::from(value) * self.prescaler())
        } else {
            Err(value)
        };
    }
    /// Advance the counters and the state machines that do not depend on bus events.
    pub fn settle(&mut self, now: u64) {
        if now < self.now {
            return;
        }
        while let Some(at) = self.sync.filter(|&at| at <= now) {
            self.synchronized(at)
        }
        self.now = now;
        let count = self.count(now);
        let period = 0x10000 * self.prescaler();
        while self.tscc & 3 == 1 && count >= self.stamp.1 {
            self.stamp.1 += period;
            self.ir |= ir::TSW;
        }
        while let Ok(zero) = self.timeout {
            if count < zero {
                break;
            }
            self.ir |= ir::TOO;
            self.timeout = if self.tocc & 6 == 0 {
                Ok(zero + (u64::from(self.top()) * self.prescaler()).max(1))
            } else {
                Err(0)
            };
        }
        // RM0433 §56.4.1, power down. The request waits for the pending frames and bus idle.
        if self.cccr & (cc::CSR | cc::CSA) == cc::CSR
            && (!self.started()
                || self.tx.pending == 0 && self.flight.is_none() && self.sync.is_none())
        {
            self.stop(now);
            self.cccr |= cc::CSA;
        }
    }
    fn stop(&mut self, now: u64) {
        if self.started() {
            self.anchor(now);
            self.flight = None;
            self.tx.stop();
            self.cccr |= cc::INIT;
            self.sync = None;
            self.control_timeout(now, false);
            if let Some(tt) = &mut self.tt {
                tt.end(now)
            }
        }
    }
    /// Wait for eleven recessive bits after INIT has been cleared and a time base exists.
    fn join(&mut self, now: u64) {
        if self.started() && self.timed() && self.sync == Some(u64::MAX) {
            self.sync = Some(self.foreign.max(now) + 11 * self.timing().bit);
        }
    }
    /// Eleven recessive bits have passed.
    fn synchronized(&mut self, at: u64) {
        if !self.off {
            self.sync = None;
            return;
        }
        // RM0433 §56.5.13. Each sequence of the Bus_Off recovery reports a Bit0 error, and
        // ECR.REC counts them.
        self.rec += 1;
        self.lec = Fault::Dominant as u32;
        self.ir |= ir::PEA;
        self.sync = Some(at + 11 * self.timing().bit);
        if self.rec >= 129 {
            let before = self.levels();
            self.off = false;
            self.tec = 0;
            self.rec = 0;
            self.sync = None;
            self.report_levels(before);
        }
    }

    /// Error warning, error passive and Bus_Off.
    fn levels(&self) -> [bool; 3] {
        let worst = self.tec.max(if self.off { 0 } else { self.rec });
        [worst >= 96, worst >= 128, self.off]
    }
    fn report_levels(&mut self, before: [bool; 3]) {
        let now = self.levels();
        for (i, flag) in [ir::EW, ir::EP, ir::BO].into_iter().enumerate() {
            if before[i] != now[i] {
                self.ir |= flag
            }
        }
    }
    fn blame(&mut self, now: u64, fault: Fault, sending: bool, data: bool) {
        if data {
            self.dlec = fault as u32;
            self.ir |= ir::PED;
        } else {
            self.lec = fault as u32;
            self.ir |= ir::PEA;
        }
        let before = self.levels();
        // ISO 11898-1. An error passive transmitter without an acknowledge keeps its counter.
        if sending && fault == Fault::Ack && before[1] {
            return;
        }
        if self.cel == 255 {
            self.ir |= ir::ELO
        } else {
            self.cel += 1
        }
        if self.restricted() {
            return;
        }
        if sending {
            self.tec += 8
        } else {
            self.rec = (self.rec + 1).min(128)
        }
        if self.tec >= 256 {
            self.off = true;
            self.rec = 0;
        }
        self.report_levels(before);
        if self.off {
            self.stop(now);
            if let Some(tt) = &mut self.tt {
                tt.bus_off(now)
            }
        }
    }

    pub fn write(&mut self, now: u64, o: u32, v: u32) {
        let open = self.configurable();
        let protected = |reg: &mut u32, mask: u32| {
            if open {
                *reg = v & mask
            }
        };
        match o {
            0x00 | 0x04 | 0x40 | 0x44 => {}
            0x0c => protected(&mut self.dbtp, 0x009f_1fff),
            0x10 => {
                if open && self.cccr & cc::TEST != 0 {
                    self.test = v & 0x70
                }
            }
            0x14 => protected(&mut self.rwd, 0xff),
            0x18 => self.control(now, v),
            0x1c => protected(&mut self.nbtp, 0xffff_ff7f),
            0x20 => {
                if open {
                    let value = self.timeout_value(now);
                    self.tscc = v & 0xf_0003;
                    self.timeout = Err(value);
                    self.restart_stamp(now);
                }
            }
            0x24 => {
                if self.tscc & 3 == 1 {
                    self.restart_stamp(now)
                }
            }
            0x28 => {
                if open {
                    self.tocc = v & 0xffff_0007;
                    self.control_timeout(now, true);
                }
            }
            0x2c => {
                if self.tocc & 6 == 0 {
                    self.control_timeout(now, true)
                }
            }
            0x48 => protected(&mut self.tdcr, 0x7f7f),
            0x50 => {
                self.ir &= !v;
                self.rx.fifos[0].lost &= v & 8 == 0;
                self.rx.fifos[1].lost &= v & 128 == 0;
                self.tx.events.lost &= v & 1 << 15 == 0;
            }
            0x54 => self.ie = v & ir::ALL,
            0x58 => self.ils = v & ir::ALL,
            0x5c => self.ile = v & 3,
            0x80..=0xbc => {
                if !self.rx.write(o, v, open) {
                    self.ir |= ir::ARA
                }
            }
            // RM0433 §56.4.1. Bus monitoring holds TXBRP in reset.
            0xd0 if self.silent_sender() => {}
            0xc0..=0xf8 => match self.tx.write(o, v, open) {
                Some(flags) => self.ir |= flags,
                None => self.ir |= ir::ARA,
            },
            // RM0433 §56.5.15: an access to a reserved address sets IR.ARA.
            _ => {
                let bus = self.bus();
                let known = (self.tt.as_mut()).is_some_and(|tt| tt.write(now, o, v, open, bus));
                if !known {
                    self.ir |= ir::ARA
                }
            }
        }
        if matches!(o, 0xa8 | 0xb8 | 0xf8) {
            self.control_timeout(now, false);
        }
    }
    fn control(&mut self, now: u64, v: u32) {
        let old = self.cccr;
        let open = self.configurable();
        let fixed = cc::DAR | cc::FDOE | cc::BRSE | cc::PXHD | cc::EFBI | cc::TXP | cc::NISO;
        let mut new = old & !cc::CSR | v & cc::CSR;
        if open {
            new = new & !fixed | v & fixed;
        }
        // Only an open configuration can set these, but software can always clear them.
        for bit in [cc::ASM, cc::MON, cc::TEST] {
            if v & bit == 0 {
                new &= !bit
            } else if open {
                new |= bit
            }
        }
        if self.held {
            new |= cc::ASM
        }
        if old & cc::CSA == 0 {
            new = new & !cc::INIT | v & cc::INIT;
        } else if v & cc::CSR == 0 {
            new &= !cc::CSA;
        }
        if old & cc::INIT != 0 {
            new = new & !cc::CCE | v & cc::CCE;
        }
        if new & cc::INIT == 0 {
            new &= !cc::CCE
        }
        if new & cc::TEST == 0 {
            self.test = 0
        }
        if new & !old & cc::INIT != 0 {
            self.stop(now);
        }
        if new & !old & cc::CCE != 0 {
            self.tx.clear();
            self.rx.clear();
            if let Some(tt) = &mut self.tt {
                tt.configure()
            }
        }
        let begin = old & !new & cc::INIT != 0;
        if begin {
            self.anchor(now);
        }
        self.cccr = new;
        if new & !old & cc::CCE != 0 {
            self.control_timeout(now, true);
        } else if begin {
            self.sync = Some(u64::MAX);
            self.join(now);
            self.control_timeout(now, false);
            if let Some(tt) = &mut self.tt {
                tt.begin(now)
            }
        }
    }
    pub fn read(&mut self, now: u64, o: u32) -> u32 {
        match o {
            0x00 => 0x3214_1218,
            0x04 => 0x8765_4321,
            0x0c => self.dbtp,
            0x10 => self.test | u32::from(self.level(now)) << 7,
            0x14 => self.rwd,
            0x18 => self.cccr,
            0x1c => self.nbtp,
            0x20 => self.tscc,
            0x24 => self.timestamp(now),
            0x28 => self.tocc,
            0x2c => self.timeout_value(now),
            0x40 => {
                let cel = std::mem::take(&mut self.cel);
                cel << 16
                    | u32::from(self.rec >= 128) << 15
                    | self.rec.min(127) << 8
                    | self.tec.min(255)
            }
            0x44 => {
                let [ew, ep, bo] = self.levels();
                let act = match &self.flight {
                    _ if !self.active() => 0,
                    None => 1,
                    Some(f) => 2 + u32::from(f.sending),
                };
                let v = self.tdcv << 16
                    | self.psr
                    | self.dlec << 8
                    | u32::from(bo) << 7
                    | u32::from(ew) << 6
                    | u32::from(ep) << 5
                    | act << 3
                    | self.lec;
                self.psr = 0;
                self.lec = 7;
                self.dlec = 7;
                v
            }
            0x48 => self.tdcr,
            0x50 => self.ir,
            0x54 => self.ie,
            0x58 => self.ils,
            0x5c => self.ile,
            0x80..=0xbc => self.rx.read(o, self.ir).unwrap_or_else(|| self.reserved()),
            0xc0..=0xf8 => self.tx.read(o).unwrap_or_else(|| self.reserved()),
            _ => {
                let value = self.tt.as_mut().and_then(|tt| tt.read(now, o));
                value.unwrap_or_else(|| self.reserved())
            }
        }
    }
    fn reserved(&mut self) -> u32 {
        self.ir |= ir::ARA;
        0
    }
    /// The level of FDCAN_RX.
    fn level(&self, now: u64) -> bool {
        if self.test >> 5 & 3 == 2 {
            return false;
        }
        self.flight
            .as_ref()
            .is_none_or(|f| (f.edges.get(f.bits(now) as usize)).is_none_or(|&(_, level)| level))
    }
    pub fn irqs(&self) -> [bool; 2] {
        let active = self.ir & self.ie;
        let [a, b] = self.tt.as_ref().map_or([false; 2], |tt| tt.irqs());
        [
            self.ile & 1 != 0 && (a || active & !self.ils != 0),
            self.ile & 2 != 0 && (b || active & self.ils != 0),
        ]
    }

    pub fn bus(&self) -> tt::Bus {
        let t = self.timing();
        tt::Bus {
            bit: t.bit,
            sample: t.sample,
            pending: self.tx.pending,
        }
    }

    /// What the controller wants to send next, and the earliest time for it.
    pub fn ready(&self, ram: &Ram) -> Option<(Order, u64)> {
        let able = self.active()
            && self.flight.is_none()
            && !self.silent_sender()
            && !self.restricted()
            && self.test >> 5 & 3 == 0;
        if !able {
            return None;
        }
        let grant = (self.tt.as_ref()).map_or(Grant::Any, |tt| tt.grant(self.tx.pending));
        let (order, after) = match grant {
            Grant::None => return None,
            Grant::Reference { after } => (Order::Reference, after),
            Grant::Buffer { index, keep } => (Order::Buffer { index, keep }, 0),
            Grant::Any => {
                let first = (self.tt.as_ref())
                    .filter(|tt| tt.first_buffer_is_reference())
                    .map(|tt| tt.identifier());
                match (self.tx.next(ram, first)?, first) {
                    (0, Some(_)) => (Order::Reference, 0),
                    (index, _) => (Order::Buffer { index, keep: false }, 0),
                }
            }
        };
        Some((order, after.max(self.resume)))
    }
    fn silent_sender(&self) -> bool {
        self.silent() && !self.loopback()
    }
    /// The frame for a start of frame bit at `now`.
    pub fn frame(&self, ram: &Ram, order: Order, now: u64) -> CanFrame {
        let buffer = |i| self.tx.frame(ram, i, self.cccr, self.levels()[1]);
        let tt = match order {
            Order::Buffer { index, .. } => return buffer(index),
            Order::Reference => self.tt.as_ref().unwrap(),
        };
        let mut f = identifier(tt.identifier());
        f.data = tt.header(now, self.timing().sample);
        if self.extended_reference() {
            let payload = buffer(0);
            let length = usize::from(payload.dlc.min(8)).max(f.data.len());
            f.data
                .extend((f.data.len()..length).map(|i| payload.data.get(i).copied().unwrap_or(0)));
        }
        f.dlc = f.data.len() as u8;
        f
    }
    /// The reference message takes more data bytes from Tx buffer 0.
    fn extended_reference(&self) -> bool {
        self.tx.pending & 1 != 0 && self.tt.as_ref().is_some_and(|tt| tt.payload())
    }
    pub fn due(&self, now: u64, ram: &Ram) -> Option<u64> {
        // An external bus asks for the frame, which must be possible as soon as it is ready.
        let send = (self.ready(ram)).and_then(|(_, after)| match self.private_wire() {
            true => Some(after.max(now).max(self.wire.idle_at())),
            false => Some(after).filter(|&at| at > now),
        });
        let wrap = (self.tscc & 3 == 1)
            .then(|| self.when(self.stamp.1))
            .flatten();
        let timeout = self.timeout.ok().and_then(|zero| self.when(zero));
        [
            self.sync.filter(|&at| at != u64::MAX),
            self.wire.next_event(),
            send,
            wrap,
            timeout,
            self.tt.as_ref().and_then(|tt| tt.due(now)),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    /// The host is on the bus when it may acknowledge or has a frame to send.
    pub fn join_host(&mut self) {
        let listens = self.host_ack || self.wire.next_event().is_some();
        self.set_host(self.loopback() || self.pins && listens, true);
    }
    fn set_host(&mut self, present: bool, sending: bool) {
        self.wire
            .configure(HOST, self.timing(), false, present || sending, false);
        let fd = Fd {
            iso: self.cccr & cc::NISO == 0,
            exceptions: true,
            data: self.fd().map_or(self.timing(), |fd| fd.data),
        };
        self.wire.set_fd(HOST, Some(fd));
    }
    pub fn service(&mut self, limit: u64, ram: &mut Ram, events: &mut Vec<Event>) {
        while let Some(now) = self.due(self.now, ram).filter(|&at| at <= limit) {
            self.settle(now);
            let bus = self.bus();
            if let Some(tt) = &mut self.tt {
                tt.step(now, bus, ram)
            }
            self.obey();
            let send = self
                .ready(ram)
                .filter(|&(_, after)| self.private_wire() && now >= after.max(self.wire.idle_at()));
            if let Some((order, _)) = send {
                let listens = self.host_ack || self.wire.next_event().is_some();
                self.set_host(self.loopback() || self.pins && listens, false);
                self.wire
                    .configure(OWN, self.timing(), false, true, self.quiet());
                self.wire.set_fd(OWN, self.fd());
                self.wire
                    .inject(OWN, now, self.frame(ram, order, now))
                    .expect("one scheduled FDCAN buffer");
            } else if self.wire.next_event() == Some(now) && self.flight.is_none() {
                let listening = self.active() && self.pins && !self.loopback();
                self.wire
                    .configure(OWN, self.timing(), self.silent(), listening, self.quiet());
                self.wire.set_fd(OWN, self.fd());
            }
            if self.wire.next_event() == Some(now) {
                let e = self.wire.step_one().unwrap();
                self.observe(now, e.end - e.start, OWN, &e, ram);
                events.push(e);
            }
        }
        self.settle(limit);
    }
    /// Error level S3 switches the CAN output off.
    fn obey(&mut self) {
        if let Some(tt) = &mut self.tt
            && std::mem::take(&mut tt.stop)
        {
            self.cccr |= cc::MON;
            self.tx.pending = 0;
        }
    }

    /// Follow a frame on the bus. It lasts `duration` kernel cycles from its start.
    pub fn observe(&mut self, now: u64, duration: u64, node: Node, e: &Event, ram: &mut Ram) {
        if e.kind != Kind::Start {
            if self.log.len() >= 256 {
                self.log.pop_front();
            }
            self.log.push_back(e.clone());
        }
        let sending = e.transmitters.contains(&node);
        if e.kind == Kind::Start {
            self.begin(now, duration, sending, e.lost.contains(&node), e, ram);
        } else if self.flight.is_some() {
            self.end(now, sending, e.receivers.contains(&node), e, ram);
        }
        self.obey();
        self.settle(now);
    }
    fn begin(
        &mut self,
        now: u64,
        duration: u64,
        sending: bool,
        lost: bool,
        e: &Event,
        ram: &mut Ram,
    ) {
        let wave = e.waveform();
        let total: u64 = wave.iter().map(|&(length, _)| length).sum();
        let scale = |t: u64| (t as u128 * duration as u128 / total.max(1) as u128) as u64;
        let tail: u64 = wave.iter().rev().take_while(|w| w.1).map(|w| w.0).sum();
        let quiet = now + duration - scale(tail);
        self.foreign = quiet;
        if !self.active() {
            if self.sync.is_some_and(|at| at != u64::MAX) {
                // A dominant bit restarts the sequence of eleven recessive bits.
                self.sync = Some((quiet + 11 * self.timing().bit).max(now + duration));
            }
            return;
        }
        let stamp = self.timestamp(now);
        self.anchor(now);
        let mut at = 0;
        let edges = wave
            .iter()
            .map(|&(length, level)| {
                at += length;
                (now + scale(at), level)
            })
            .collect();
        let sample = self.timing().sample;
        let order = (self.ready(ram))
            .filter(|_| sending || lost)
            .map(|(order, _)| order);
        if let Some(tt) = &mut self.tt {
            tt.capture(now + sample)
        }
        if let Some(order) = order {
            let frame = self.frame(ram, order, now);
            match order {
                Order::Buffer { index, keep } => {
                    self.tx.start(ram, index, None, &frame, stamp);
                    if keep {
                        self.tx.keep()
                    }
                }
                Order::Reference => {
                    let id = self.tt.as_ref().unwrap().identifier();
                    let first = self.tt.as_ref().unwrap().first_buffer_is_reference();
                    if first || self.extended_reference() {
                        self.tx.start(ram, 0, Some(id), &frame, stamp);
                    }
                }
            }
            if let Some(tt) = &mut self.tt {
                tt.transmit(!lost, ram)
            }
            if lost && (self.cccr & cc::DAR != 0 || self.tx.cancelled()) {
                self.ir |= self.tx.finish(ram, false, self.cccr & cc::DAR != 0);
            } else if lost {
                self.tx.stop();
            }
        }
        if sending && e.frame.fd && e.frame.brs && self.dbtp >> 23 & 1 != 0 {
            // The pins have no transmitter delay, so only the configured offset remains.
            let offset = (self.tdcr >> 8 & 127).max(self.tdcr & 127);
            self.tdcv = offset;
        } else if sending {
            self.tdcv = 0;
        }
        self.rx.stamp = stamp;
        self.flight = Some(Flight {
            start: now,
            end: now + duration,
            edges,
            order,
            sending,
        });
    }
    fn end(&mut self, now: u64, sending: bool, readable: bool, e: &Event, ram: &mut Ram) {
        self.anchor(now);
        let flight = self.flight.take().unwrap();
        debug_assert_eq!(flight.sending, sending);
        let before = self.levels();
        let data = e.in_data_phase();
        self.buffered = false;
        if e.reserved && !sending && self.fd().is_some_and(|fd| fd.exceptions) {
            // ISO 11898-1:2015 §10.9.5, protocol exception event.
            self.psr |= ps::PXE;
            self.sync = Some((self.foreign + 11 * self.timing().bit).max(now));
            return;
        }
        // A controller that sends no error flag still sees its own reason to drop the frame.
        let own = || match self.fd() {
            None if e.frame.fd => Fault::Form,
            Some(fd) if e.frame.fd && e.fd.is_some_and(|other| other.iso != fd.iso) => Fault::Crc,
            _ => Fault::Stuff,
        };
        let kind = match e.kind {
            Kind::Delivered if !sending && !readable => Kind::Error(own()),
            // Another node raises these errors, and its flag is all that a receiver sees.
            Kind::Error(Fault::Ack) if !sending => Kind::Error(Fault::Form),
            Kind::Error(Fault::Recessive | Fault::Dominant) if !sending => {
                Kind::Error(Fault::Stuff)
            }
            kind => kind,
        };
        let mut pause = 0;
        match kind {
            Kind::Delivered => {
                self.lec = 0;
                if e.frame.fd && e.frame.brs {
                    self.dlec = 0
                }
                if sending {
                    self.tec = self.tec.saturating_sub(u32::from(!self.restricted()));
                    if let (Some(tt), Some(Order::Buffer { index, .. })) =
                        (&mut self.tt, flight.order)
                    {
                        tt.finish(Some(index), ram)
                    }
                    self.ir |= self.tx.finish(ram, true, self.cccr & cc::DAR != 0);
                    if self.cccr & cc::TXP != 0 {
                        pause = 2
                    }
                }
                if !sending || self.loopback() {
                    if !self.restricted() {
                        self.rec = match self.rec {
                            128.. => 127,
                            n => n.saturating_sub(1),
                        }
                    }
                    if e.frame.fd {
                        self.psr = self.psr & !(ps::RESI | ps::RBRS)
                            | ps::REDL
                            | if e.frame.esi { ps::RESI } else { 0 }
                            | if e.frame.brs { ps::RBRS } else { 0 };
                    }
                    let stored = self.rx.receive(&e.frame, ram);
                    self.ir |= stored;
                    self.buffered = stored & ir::DRX != 0;
                }
                if let Some(tt) = &mut self.tt {
                    let reference = flight.order == Some(Order::Reference);
                    tt.message(now, &e.frame, sending, reference, self.rx.accepted, ram);
                }
                self.report_levels(before);
            }
            Kind::Error(fault) => {
                if let Some(tt) = self.tt.as_mut().filter(|_| sending) {
                    tt.finish(None, ram)
                }
                if sending {
                    let dar = self.cccr & cc::DAR != 0;
                    if dar || self.tx.cancelled() {
                        self.ir |= self.tx.finish(ram, false, dar)
                    } else {
                        self.tx.stop()
                    }
                } else if let Some(bits) = e.error_after {
                    self.rx.spoil(&e.frame, bits, ram)
                }
                self.blame(now, fault, sending, data);
            }
            Kind::Start => unreachable!(),
        }
        // ISO 11898-1: three bits of intermission, and eight more after an error passive
        // transmitter.
        let suspend = if sending && self.levels()[1] { 8 } else { 0 };
        self.resume = now + self.timing().bit * (3 + suspend + pause);
        self.control_timeout(now, false);
    }
}
