//! Time-triggered operation of FDCAN1: reference messages, trigger memory, local, cycle and
//! global time, gaps, and error levels. RM0433 §§56.4.8 to 56.4.18, 56.4.24 and 56.6.
//!
//! Time marks count eighths of a network time unit (NTU) of the local time. The manual calls
//! the lower three bits the fractional part.
use super::{RAM_WORDS, cell::Ram, rx::word};
use mimop::can::CanFrame;
use serde::{Deserialize, Serialize};

/// Cycle time and global time have 16 integer and 3 fractional bits.
const WRAP: u64 = 1 << 19;

/// FDCAN_TTIR.
pub(super) mod ti {
    pub const SBC: u32 = 1;
    pub const SMC: u32 = 1 << 1;
    pub const CSM: u32 = 1 << 2;
    pub const SOG: u32 = 1 << 3;
    pub const RTMI: u32 = 1 << 4;
    pub const TTMI: u32 = 1 << 5;
    pub const SWE: u32 = 1 << 6;
    pub const GTW: u32 = 1 << 7;
    pub const GTD: u32 = 1 << 8;
    pub const GTE: u32 = 1 << 9;
    pub const TXU: u32 = 1 << 10;
    pub const TXO: u32 = 1 << 11;
    pub const SE1: u32 = 1 << 12;
    pub const SE2: u32 = 1 << 13;
    pub const ELC: u32 = 1 << 14;
    pub const IWT: u32 = 1 << 15;
    pub const WT: u32 = 1 << 16;
    pub const AW: u32 = 1 << 17;
    pub const CER: u32 = 1 << 18;
    pub const ALL: u32 = 0x7_ffff;
}
/// FDCAN_TTOCN.
mod on {
    pub const SGT: u32 = 1;
    pub const ECS: u32 = 1 << 1;
    pub const SWP: u32 = 1 << 2;
    pub const RTIE: u32 = 1 << 5;
    pub const TTIE: u32 = 1 << 8;
    pub const GCS: u32 = 1 << 9;
    pub const FGP: u32 = 1 << 10;
    pub const TMG: u32 = 1 << 11;
    pub const NIG: u32 = 1 << 12;
    pub const ESCN: u32 = 1 << 13;
    /// Bits that keep the written value.
    pub const PLAIN: u32 = 0x2bfc;
}

/// TTOST.SYS.
const OUT: u32 = 0;
const SYNCHRONIZING: u32 = 1;
const IN_GAP: u32 = 2;
const IN_SCHEDULE: u32 = 3;
/// TTOST.MS.
const SLAVE: u32 = 1;
const BACKUP: u32 = 2;
const MASTER: u32 = 3;

/// Output pulses for other peripherals.
pub const PULSE_CYCLE: u8 = 1;
pub const PULSE_MARK: u8 = 2;
pub const PULSE_TRIGGER: u8 = 4;

/// Local time. `base` counts 2^-16 of an eighth NTU, so a change of the rate loses nothing
/// that a register could show.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Local {
    at: u64,
    base: u64,
    /// `base` units per kernel cycle as a fraction.
    rate: Option<(u64, u64)>,
}
impl Local {
    fn fine(&self, now: u64) -> u64 {
        let elapsed = now.saturating_sub(self.at) as u128;
        self.base
            + self
                .rate
                .map_or(0, |(n, d)| (elapsed * n as u128 / d as u128) as u64)
    }
    fn at(&self, now: u64) -> u64 {
        self.fine(now) >> 16
    }
    /// The first kernel cycle at which the local time has reached `mark`.
    fn when(&self, mark: u64) -> Option<u64> {
        let (n, d) = self.rate?;
        let units = (mark << 16).saturating_sub(self.base) as u128;
        Some(self.at + (units * d as u128).div_ceil(n as u128) as u64)
    }
}

/// An element of the trigger memory.
#[derive(Clone, Copy)]
struct Trigger {
    mark: u64,
    code: u32,
    internal: bool,
    external: bool,
    kind: u32,
    extended: bool,
    number: u32,
    status: u32,
}
const REFERENCE: u32 = 0;
const REFERENCE_GAP: u32 = 1;
const SINGLE: u32 = 2;
const CONTINUOUS: u32 = 3;
const ARBITRATION: u32 = 4;
const MERGED: u32 = 5;
const WATCH: u32 = 6;
const WATCH_GAP: u32 = 7;
const RX: u32 = 8;
const TIME_BASE: u32 = 9;

/// A cycle code holds the repeat factor in its highest bit and the first cycle below it.
fn matches(code: u32, cycle: u32) -> bool {
    let repeat = if code == 0 { 1 } else { 1 << code.ilog2() };
    code & (repeat - 1) == cycle & (repeat - 1)
}

/// The time window of one or more Tx triggers.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Window {
    kind: u32,
    /// Tx buffers and their trigger memory elements, in the order of the triggers.
    slots: Vec<(u32, usize)>,
    /// A transmission can start before this local time.
    end: u64,
    sending: bool,
}

/// The last trigger that became active, for the checks of the trigger list.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Previous {
    kind: u32,
    /// End of its Tx enable window in cycle time.
    guard: u64,
}

/// What the controller around the time-triggered part provides.
#[derive(Clone, Copy)]
pub(super) struct Bus {
    pub bit: u64,
    pub sample: u64,
    /// FDCAN_TXBRP.
    pub pending: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grant {
    /// Event-driven operation, where only buffer 0 may be a reference message.
    Any,
    Reference {
        after: u64,
    },
    Buffer {
        index: usize,
        keep: bool,
    },
    None,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Tt {
    memory: u32,
    reference: u32,
    ocf: u32,
    mlm: u32,
    turcf: u32,
    ocn: u32,
    gtp: u32,
    tmk: u32,
    ir: u32,
    ie: u32,
    ils: u32,
    cpt: u32,
    csm: u32,
    select: u32,
    nav: u32,

    /// Kernel cycles per time quantum.
    quantum: Option<(u64, u64)>,
    started: bool,
    local: Local,
    ref_mark: u64,
    sync_mark: u64,
    /// Global time minus local time, and the value it approaches through the filter.
    offset: u64,
    target: u64,
    slew: Option<u64>,
    wrap: u64,
    /// Local and global time of the last reference message of another master.
    compared: Option<(u64, u64)>,
    speed: bool,
    phase: bool,

    sync: u32,
    role: u32,
    priority: u32,
    cycle: u32,
    gap: bool,
    gap_started: bool,
    gap_finished: bool,
    wait_clock: bool,
    wait_time: bool,
    locked: bool,
    expired: bool,
    /// The TTIR error flags that currently hold the error level up.
    severe: bool,
    causes: u32,
    /// Conditions of SE1 and SE2 seen in this matrix cycle.
    seen: u32,
    rto: i32,

    /// Process the trigger list from `index` on.
    reload: bool,
    index: usize,
    mark: Option<u64>,
    previous: Option<Previous>,
    frozen: bool,
    heard: bool,
    /// A reference message is requested, for kernel cycle `_` or later.
    request: Option<u64>,
    window: Option<Window>,
    transmissions: u32,
    /// List and index of the filter that matched the last message.
    accepted: Option<(bool, u32)>,
    register_from: u64,
    watchdog: Option<u64>,
    /// Level 0 marks that the cycle time has passed.
    passed: u8,
    events: u8,
    stops: u8,
    aligned: bool,
    pub pulses: u8,
    /// The controller has to enter bus monitoring.
    pub stop: bool,
}
impl Default for Tt {
    fn default() -> Self {
        Self {
            memory: 0,
            reference: 0,
            ocf: 1 << 16,
            mlm: 0,
            turcf: 0x1000 << 16,
            ocn: 0,
            gtp: 0,
            tmk: 0,
            ir: 0,
            ie: 0,
            ils: 0,
            cpt: 0,
            csm: 0,
            select: 0,
            nav: 0x10000,
            quantum: Some((1, 1)),
            started: false,
            local: Local::default(),
            ref_mark: 0,
            sync_mark: 0,
            offset: 0,
            target: 0,
            slew: None,
            wrap: 0,
            compared: None,
            speed: true,
            phase: false,
            sync: OUT,
            role: 0,
            priority: 0,
            cycle: 63,
            gap: false,
            gap_started: false,
            gap_finished: false,
            wait_clock: false,
            wait_time: false,
            locked: false,
            expired: false,
            severe: false,
            causes: 0,
            seen: 0,
            rto: 0,
            reload: false,
            index: 0,
            mark: None,
            previous: None,
            frozen: false,
            heard: false,
            request: None,
            window: None,
            transmissions: 0,
            accepted: None,
            register_from: 0,
            watchdog: None,
            passed: 0,
            events: 0,
            stops: 0,
            aligned: false,
            pulses: 0,
            stop: false,
        }
    }
}

impl Tt {
    pub fn valid(&self) -> bool {
        self.local.rate.is_none_or(|(n, d)| n > 0 && d > 0)
            && self.quantum.is_none_or(|(n, d)| n > 0 && d > 0)
            && self.index <= 64
            && (self.mark.is_none() || self.index < (self.memory >> 16 & 127).min(64) as usize)
            && self.sync < 4
            && self.role < 4
            && (-127..=127).contains(&self.rto)
            && (self.window.as_ref()).is_none_or(|w| w.slots.iter().all(|s| s.0 < 32 && s.1 < 64))
    }

    /// `None` in event-driven operation.
    fn level(&self) -> Option<u32> {
        [None, Some(1), Some(2), Some(0)][(self.ocf & 3) as usize]
    }
    /// The trigger memory controls the transmissions.
    fn scheduled(&self) -> bool {
        matches!(self.ocf & 3, 1 | 2)
    }
    fn potential_master(&self) -> bool {
        self.ocf >> 4 & 1 != 0
    }
    /// RM0433 §56.4.10. Level 1 ignores Next_is_Gap.
    fn gaps(&self) -> bool {
        self.ocf & 3 == 2 && self.ocf >> 3 & 1 != 0
    }
    fn elt(&self) -> bool {
        self.turcf >> 31 != 0
    }
    fn nc(&self) -> u32 {
        0x10000 | self.turcf & 0xffff
    }
    pub fn error_level(&self) -> u32 {
        match self.causes {
            _ if self.severe => 3,
            c if c & (ti::TXO | ti::SE2) != 0 => 2,
            0 => 0,
            _ => 1,
        }
    }
    fn offset_value(&self) -> i32 {
        if self.error_level() == 2 {
            127
        } else {
            self.rto
        }
    }
    fn initial_offset(&self) -> i32 {
        (self.ocf >> 8 & 127) as i32
    }

    fn global(&self, local: u64) -> u64 {
        (local + self.offset) % WRAP
    }
    fn set_rate(&mut self, now: u64) {
        let rate = self
            .quantum
            .filter(|_| self.started || self.elt())
            .map(|(n, d)| {
                let dc = u64::from(self.turcf >> 16 & 0x3fff).max(1);
                ((dc * d) << 19, u64::from(self.nav) * n)
            });
        if self.local.rate != rate {
            self.local = Local {
                at: now,
                base: self.local.fine(now),
                rate,
            }
        }
    }
    pub fn set_quantum(&mut self, now: u64, quantum: Option<(u64, u64)>) {
        self.quantum = quantum;
        self.set_rate(now);
    }

    /// CCCR.INIT has been cleared.
    pub fn begin(&mut self, now: u64) {
        self.configure();
        self.started = true;
        if !self.elt() {
            self.nav = self.nc();
        }
        self.set_rate(now);
        let local = self.local.at(now);
        self.restart(local);
        self.sync_mark = local;
        self.register_from = self.register_from.max(local);
        self.wrap = local;
        self.rto = if self.potential_master() {
            self.initial_offset()
        } else {
            0
        };
        let limit = u64::from(self.ocf >> 16 & 255) * 256 * 8;
        self.watchdog = (self.scheduled() && limit > 0).then_some(local + limit);
    }
    /// Start the trigger list at cycle time 0.
    fn restart(&mut self, local: u64) {
        self.ref_mark = local;
        self.index = 0;
        self.previous = None;
        self.mark = None;
        self.frozen = false;
        self.passed = 0;
        self.heard = false;
        self.reload = self.scheduled();
    }
    /// CCCR.INIT has been set.
    pub fn end(&mut self, now: u64) {
        self.started = false;
        self.set_rate(now);
        self.leave();
    }
    /// Software opened the configuration, which ends error level S3.
    pub fn configure(&mut self) {
        self.leave();
        self.severe = false;
        self.causes = 0;
        self.seen = 0;
        self.expired = false;
        self.cycle = 63;
        self.priority = 0;
        self.transmissions = 0;
        self.accepted = None;
        self.gap = false;
        self.gap_finished = false;
        self.gap_started = false;
        self.wait_time = false;
        self.wait_clock = false;
        self.speed = true;
    }
    /// Lose the synchronization with the schedule.
    fn leave(&mut self) {
        self.set_state(OUT, 0);
        self.reload = false;
        self.mark = None;
        self.request = None;
        self.window = None;
        self.compared = None;
        self.slew = None;
        self.phase = false;
        self.watchdog = None;
    }
    fn set_state(&mut self, sync: u32, role: u32) {
        if (self.sync, self.role) != (sync, role) {
            self.ir |= ti::CSM;
            self.sync = sync;
            self.role = role;
        }
        if role != MASTER && self.locked {
            self.locked = false;
            self.ir |= ti::CSM;
        }
    }
    fn fail(&mut self, now: u64) {
        let before = self.error_level();
        self.severe = true;
        self.leave();
        if self.scheduled() {
            self.stop = true;
        } else {
            self.ir |= ti::GTE | ti::GTD;
            self.speed = false;
        }
        self.nav = self.nc();
        self.set_rate(now);
        self.report(before);
    }
    pub fn bus_off(&mut self, now: u64) {
        if self.level().is_some() {
            self.fail(now)
        }
    }
    fn report(&mut self, before: u32) {
        if self.error_level() != before {
            self.ir |= ti::ELC
        }
    }
    fn set_cause(&mut self, flag: u32, active: bool) {
        let before = self.error_level();
        if active {
            self.causes |= flag;
            self.ir |= flag;
        } else {
            self.causes &= !flag;
        }
        self.report(before);
    }

    fn element(&self, ram: &Ram, i: usize) -> Option<Trigger> {
        let count = (self.memory >> 16 & 127).min(64) as usize;
        if i >= count {
            return None;
        }
        let at = word(self.memory, i as u32, 2);
        let (a, b) = (ram[at % RAM_WORDS], ram[(at + 1) % RAM_WORDS]);
        Some(Trigger {
            mark: u64::from(a >> 16) * 8,
            code: a >> 8 & 127,
            internal: a >> 5 & 1 != 0,
            external: a >> 4 & 1 != 0,
            kind: a & 15,
            extended: b >> 23 & 1 != 0,
            number: b >> 16 & 127,
            status: b & 7,
        })
    }

    /// Find the next trigger of this basic cycle and check its place in the list.
    fn load(&mut self, now: u64, ram: &Ram) {
        self.reload = false;
        self.mark = None;
        let before_first = self.sync == OUT && self.gaps();
        let in_gap = self.sync == IN_GAP || before_first;
        let found = loop {
            // The list ends with a watch trigger, so the FSE never gets past its last element.
            let Some(t) = self.element(ram, self.index) else {
                break None;
            };
            let skip = match t.kind {
                // In a gap, this trigger only marks the end of the last basic cycle.
                REFERENCE => before_first,
                WATCH => in_gap,
                REFERENCE_GAP | WATCH_GAP => !in_gap,
                SINGLE..=MERGED | RX | TIME_BASE => !matches(t.code, self.cycle),
                _ => break None,
            };
            if !skip {
                break Some(t);
            }
            self.index += 1;
        };
        let Some(t) = found else {
            return self.misconfigured(now);
        };
        let passed = self.local.at(now) - self.ref_mark;
        let reference = matches!(t.kind, REFERENCE | REFERENCE_GAP);
        let mark = if reference {
            let mark = (t.mark as i64 + i64::from(self.offset_value()) * 8).max(0) as u64;
            // The external event can ask for a reference message earlier than now.
            mark.max(if self.aligned { passed } else { 0 })
        } else {
            t.mark
        };
        let wrong = self.previous.is_some_and(|p| match (p.kind, t.kind) {
            (MERGED, MERGED | ARBITRATION | RX | TIME_BASE) => false,
            (MERGED, _) => true,
            (REFERENCE | REFERENCE_GAP, SINGLE..=MERGED) => true,
            _ => mark < p.guard,
        });
        if wrong || mark >> 3 < passed >> 3 || reference && !self.potential_master() {
            return self.misconfigured(now);
        }
        self.mark = Some(self.ref_mark + mark);
    }
    fn misconfigured(&mut self, now: u64) {
        self.ir |= ti::CER;
        self.fail(now);
    }

    fn activate(&mut self, now: u64, bus: Bus, ram: &mut Ram) {
        let t = self.element(ram, self.index).expect("loaded trigger");
        let mark = self.mark.take().unwrap();
        let synchronized = self.sync >= IN_GAP;
        // The Tx_Ref_Trigger is not valid in a gap. It is the end of the basic cycle there.
        let gap_begins = t.kind == REFERENCE && self.sync == IN_GAP;
        if synchronized && !gap_begins {
            if t.internal {
                self.ir |= ti::TTMI
            }
            if t.external && self.ocn & on::TTIE != 0 {
                self.pulses |= PULSE_TRIGGER
            }
        }
        let mut guard = 0;
        match t.kind {
            _ if gap_begins => {
                self.gap_started = true;
                if self.ocn & on::FGP != 0 {
                    self.request_reference(mark, bus)
                }
            }
            REFERENCE | REFERENCE_GAP => self.request_reference(mark, bus),
            SINGLE..=MERGED => {
                guard = mark - self.ref_mark + u64::from((self.mlm >> 8 & 15) + 1) * 8;
                if self.sync != OUT {
                    self.transmissions += 1;
                    if self.transmissions > self.mlm >> 16 & 4095 {
                        self.set_cause(ti::TXO, true)
                    }
                }
                if synchronized {
                    self.open(t, self.ref_mark + guard, bus, ram)
                }
            }
            RX => {
                if synchronized {
                    let expected = self.accepted.take() == Some((t.extended, t.number));
                    self.count(self.index, !expected, ram);
                }
            }
            TIME_BASE => {}
            // Nobody has sent anything yet, so the node waits for the initialization watch.
            _ if self.sync == OUT && !self.heard => return,
            _ => {
                self.ir |= ti::WT;
                return self.fail(now);
            }
        }
        // A merged window stays open across other triggers until its Tx_Trigger_Arbitration.
        let merged = self.previous.is_some_and(|p| p.kind == MERGED);
        self.previous = Some(Previous {
            kind: if merged && matches!(t.kind, RX | TIME_BASE) {
                MERGED
            } else {
                t.kind
            },
            guard,
        });
        self.index += 1;
        self.load(now, ram);
    }

    /// RM0433 §56.4.9: a basic cycle lasts one NTU and one bit longer than the time mark.
    fn request_reference(&mut self, mark: u64, bus: Bus) {
        let time = self.local.when(mark + 8).unwrap_or(0);
        self.request = Some(time + bus.bit - bus.sample);
    }

    fn open(&mut self, t: Trigger, end: u64, bus: Bus, ram: &mut Ram) {
        let number = t.number & 31;
        let slot = (number, self.index);
        let allowed = self.error_level() < 2 && bus.pending >> number & 1 != 0;
        let merged = self.window.take_if(|w| w.kind == MERGED);
        match t.kind {
            SINGLE | CONTINUOUS if !allowed => self.count(self.index, false, ram),
            MERGED | ARBITRATION if merged.is_some() || t.kind == MERGED => {
                let mut w = merged.unwrap_or(Window {
                    kind: MERGED,
                    slots: vec![],
                    end: 0,
                    sending: false,
                });
                // The Tx handler holds three messages, and a fourth request is ignored.
                if allowed && w.slots.len() < 3 && !w.slots.contains(&slot) {
                    w.slots.push(slot)
                }
                // The window stays open until the trigger that closes it.
                w.end = if t.kind == MERGED { u64::MAX } else { end };
                self.window = Some(w);
                self.read_ahead(t.kind, bus, ram);
            }
            _ if !allowed => {}
            kind => {
                self.window = Some(Window {
                    kind,
                    slots: vec![slot],
                    end,
                    sending: false,
                })
            }
        }
    }
    /// Inside a merged window, a message may start before its time mark.
    fn read_ahead(&mut self, kind: u32, bus: Bus, ram: &Ram) {
        if kind != MERGED || self.error_level() >= 2 {
            return;
        }
        let next = (self.index + 1..64)
            .map_while(|i| Some((i, self.element(ram, i)?)))
            .find(|(_, t)| {
                matches!(t.kind, SINGLE..=MERGED) && matches(t.code, self.cycle)
                    || t.kind < SINGLE
                    || t.kind > TIME_BASE
            });
        if let (Some((i, t)), Some(w)) = (next, &mut self.window)
            && matches!(t.kind, MERGED | ARBITRATION)
            && bus.pending >> (t.number & 31) & 1 != 0
            && w.slots.len() < 3
        {
            w.slots.push((t.number & 31, i))
        }
    }

    /// Update a message status count, and follow the two scheduling errors.
    fn count(&mut self, index: usize, error: bool, ram: &mut Ram) {
        let Some(t) = self.element(ram, index) else {
            return;
        };
        let status = if error {
            (t.status + 1).min(7)
        } else {
            t.status.saturating_sub(1)
        };
        let at = (word(self.memory, index as u32, 2) + 1) % RAM_WORDS;
        ram[at] = ram[at] & !7 | status;
        let found = self.schedule_errors(ram);
        self.seen |= found;
        for flag in [ti::SE1, ti::SE2] {
            if found & !self.causes & flag != 0 {
                self.set_cause(flag, true)
            }
        }
    }
    fn schedule_errors(&self, ram: &Ram) -> u32 {
        let exclusive = (0..64)
            .map_while(|i| self.element(ram, i))
            .take_while(|t| t.kind <= TIME_BASE)
            .filter(|t| matches!(t.kind, SINGLE | CONTINUOUS | RX));
        let (mut low, mut high, mut flags) = (7, 0, 0);
        for t in exclusive {
            low = low.min(t.status);
            high = high.max(t.status);
            if t.status == 7 {
                flags |= if t.kind == RX { ti::SE1 } else { ti::SE2 }
            }
        }
        if high > low + 2 {
            flags |= ti::SE1
        }
        flags
    }

    pub fn grant(&self, pending: u32) -> Grant {
        if !self.scheduled() {
            return Grant::Any;
        }
        if let Some(after) = self.request {
            return Grant::Reference { after };
        }
        self.window
            .as_ref()
            .filter(|w| !w.sending && self.error_level() < 2)
            .and_then(|w| {
                let slot = w.slots.iter().find(|s| pending >> s.0 & 1 != 0)?;
                Some(Grant::Buffer {
                    index: slot.0 as usize,
                    keep: w.kind == CONTINUOUS,
                })
            })
            .unwrap_or(Grant::None)
    }
    /// Buffer 0 holds the reference message in level 0.
    pub fn first_buffer_is_reference(&self) -> bool {
        self.level() == Some(0) && self.potential_master()
    }
    pub fn payload(&self) -> bool {
        self.reference >> 31 != 0
    }
    /// The identifier in the format of a Tx buffer element.
    pub fn identifier(&self) -> u32 {
        self.reference & 0x5fff_ffff
    }

    /// The bytes that the FSE puts at the start of a reference message, if it starts now.
    pub fn header(&self, now: u64, sample: u64) -> Vec<u8> {
        let last = self.mlm & 63;
        let cycle = if self.cycle >= last {
            0
        } else {
            self.cycle + 1
        };
        let high = self.events_level();
        let gap = self.gaps() && (self.ocn & on::NIG != 0 || self.ocn & on::GCS != 0 && high);
        let mut bytes = vec![u8::from(gap) << 7 | cycle as u8];
        if self.level() != Some(1) {
            let preset = if self.wait_time {
                self.preset() + WRAP
            } else {
                0
            };
            let mark = self.global(self.local.at(now + sample) + preset);
            let [low, high, ..] = ((mark >> 3) as u32).to_le_bytes();
            bytes.extend([(mark as u8 & 7) << 5 | u8::from(self.wait_time), low, high]);
        }
        bytes
    }
    /// TTGTP.TP in eighths, modulo the global time.
    fn preset(&self) -> u64 {
        u64::from(self.gtp & 0xffff) * 8
    }

    /// The sample point of a start of frame bit.
    pub fn capture(&mut self, at: u64) {
        self.sync_mark = self.local.at(at)
    }
    /// A frame of a time window is on the bus, or has lost the arbitration.
    pub fn transmit(&mut self, won: bool, ram: &mut Ram) {
        if self.request.is_some() {
            return;
        }
        if let Some(w) = &mut self.window {
            w.sending = true
        }
        if !won {
            self.finish(None, ram)
        }
    }
    /// The frame of a time window ended. `sent` is the buffer that was sent.
    pub fn finish(&mut self, sent: Option<usize>, ram: &mut Ram) {
        let Some(w) = self.window.as_mut().filter(|w| w.sending) else {
            return;
        };
        w.sending = false;
        if w.kind == MERGED {
            if let Some(i) = sent {
                w.slots.retain(|s| s.0 as usize != i)
            }
            return;
        }
        let w = self.window.take().unwrap();
        if w.kind != ARBITRATION {
            self.count(w.slots[0].1, sent.is_none(), ram)
        }
    }

    fn is_reference(&self, f: &CanFrame) -> bool {
        let extended = self.reference >> 30 & 1 != 0;
        let id = self.reference & 0x1fff_ffff;
        let id = if extended { id } else { id >> 18 };
        let least = if self.level() == Some(1) { 1 } else { 4 };
        self.level().is_some()
            && !f.remote
            && f.extended == extended
            && (f.id ^ id) & !7 == 0
            && f.data.len() >= least
    }
    /// A frame is valid. `accepted` is the filter that matched it.
    pub fn message(
        &mut self,
        now: u64,
        f: &CanFrame,
        sent: bool,
        reference: bool,
        accepted: Option<(bool, u32)>,
        ram: &mut Ram,
    ) {
        if self.level().is_none() || self.severe && self.scheduled() {
            return;
        }
        if !sent {
            self.accepted = accepted;
        }
        if if sent {
            reference
        } else {
            self.is_reference(f)
        } {
            // RM0433 §56.4.10: after the initialization watch, only a time slave resumes.
            if !self.frozen || !self.potential_master() {
                self.cycle(now, f, sent, ram)
            }
        } else if !sent {
            self.heard = true;
        }
    }

    /// A reference message starts a basic cycle.
    fn cycle(&mut self, now: u64, f: &CanFrame, sent: bool, ram: &mut Ram) {
        let level = self.level().unwrap();
        let first = self.sync == OUT;
        let gap = f.data[0] >> 7 != 0 && self.gaps();
        let jump = level != 1 && f.data[1] & 1 != 0;
        self.csm = (self.sync_mark.wrapping_sub(self.ref_mark) >> 3) as u32 & 0xffff;
        let before = self.ref_mark;
        self.restart(self.sync_mark);
        self.request = None;
        self.window = None;
        self.accepted = None;
        self.aligned = false;
        self.cycle = u32::from(f.data[0] & 63);
        self.priority = f.id & 7;
        if !self.scheduled() && self.severe {
            let level = self.error_level();
            self.severe = false;
            self.report(level);
        }

        let sync = match (self.sync, level) {
            (OUT, _) => SYNCHRONIZING,
            (SYNCHRONIZING, 0) if jump || f.data[0] >> 7 != 0 => SYNCHRONIZING,
            _ if gap => IN_GAP,
            _ => IN_SCHEDULE,
        };
        let role = match sent {
            true => MASTER,
            false if self.potential_master() => BACKUP,
            false => SLAVE,
        };
        self.set_state(sync, role);
        if level != 1 {
            self.follow_global(now, f, sent, jump, before);
        }
        if sent && self.wait_clock {
            self.nav = self.nc();
            self.set_rate(now);
        }
        self.wait_clock = false;
        if jump || !sent {
            self.wait_time = false;
            self.gtp &= 0xffff_0000;
        }

        self.gap = gap;
        self.gap_started = false;
        self.gap_finished = false;
        self.ocn &= !(on::FGP | on::TMG | on::NIG);
        self.ir |=
            ti::SBC | if self.cycle == 0 { ti::SMC } else { 0 } | if gap { ti::SOG } else { 0 };
        let starts = [false, true, self.cycle == 0, false][(self.mlm >> 6 & 3) as usize];
        if starts {
            self.pulses |= PULSE_CYCLE
        }

        if sent {
            self.rto = 0;
        } else if self.potential_master() {
            // ISO 11898-4. A master with a higher priority waits for its offset to expire. One
            // with a lower priority is overtaken a little earlier in each cycle.
            self.rto = if self.priority < self.reference_priority() {
                self.initial_offset()
            } else if self.rto > 0 {
                0
            } else {
                (self.rto - 1).max(-127)
            };
        }
        if self.scheduled() && (self.cycle == 0 || first) {
            self.matrix(first, ram);
        }
        let local = self.local.at(now);
        self.register_from = self.register_from.max(local);
        self.wrap = self.wrap.max(local);
    }
    fn reference_priority(&self) -> u32 {
        let id = self.reference & 0x1fff_ffff;
        if self.reference >> 30 & 1 != 0 {
            id & 7
        } else {
            id >> 18 & 7
        }
    }

    /// Judge the matrix cycle that has ended.
    fn matrix(&mut self, first: bool, ram: &Ram) {
        let expected = self.mlm >> 16 & 4095;
        let count = std::mem::take(&mut self.transmissions);
        if !first {
            if count <= expected && self.causes & ti::TXO != 0 {
                self.set_cause(ti::TXO, false);
            }
            self.set_cause(ti::TXU, count < expected);
            for flag in [ti::SE1, ti::SE2] {
                if self.seen & flag == 0 && self.causes & flag != 0 {
                    self.set_cause(flag, false)
                }
            }
        }
        self.seen = self.schedule_errors(ram);
    }

    /// Compare the local time with the time of the master. RM0433 §56.4.13.
    fn follow_global(&mut self, now: u64, f: &CanFrame, sent: bool, jump: bool, before: u64) {
        if sent {
            // The master sends its own view of the global time.
            if jump {
                self.offset = (self.offset + self.preset()) % WRAP;
                self.ir |= ti::GTD;
            }
            self.target = self.offset;
            self.slew = None;
            self.compared = None;
            self.speed = true;
            self.phase = true;
            return;
        }
        let master =
            u64::from(u16::from_le_bytes([f.data[2], f.data[3]])) * 8 + u64::from(f.data[1] >> 5);
        let last = self.compared.replace((self.ref_mark, master));
        if jump {
            self.ir |= ti::GTD;
        } else if let Some((mark, global)) = last.filter(|&(mark, _)| mark == before) {
            let local = self.ref_mark - mark;
            let remote = (master + WRAP - global) % WRAP;
            let limit = 1u64 << ((self.ocf >> 5 & 7) + 5);
            let numerator = (remote > 0 && local < WRAP)
                .then(|| (u64::from(self.nav) * local + remote / 2) / remote)
                .filter(|n| n.abs_diff(self.nc().into()) <= limit);
            self.speed = numerator.is_some();
            match numerator {
                Some(n) if self.ocf >> 25 & 1 != 0 && self.sync >= IN_GAP => self.nav = n as u32,
                Some(_) => {}
                None => self.ir |= ti::GTE,
            }
            self.set_rate(now);
        }
        self.target = (master + WRAP - self.ref_mark % WRAP) % WRAP;
        let filtered = self.ocf >> 24 & 1 != 0 && self.phase && self.speed && !jump;
        if filtered && self.target != self.offset {
            // The manual leaves the filter open. Here the global time catches up by one
            // eighth per NTU, which keeps it continuous and monotonic.
            self.phase = false;
            self.slew = Some(self.local.at(now) + 8);
        } else if self.slew.is_none() || !filtered {
            self.offset = self.target;
            self.slew = None;
            self.phase = self.speed;
        }
    }
    fn approach(&mut self, at: u64) {
        let before = self.global(at);
        let ahead = (self.target + WRAP - self.offset) % WRAP;
        let step = if ahead < WRAP / 2 { 1 } else { WRAP - 1 };
        self.offset = (self.offset + step) % WRAP;
        if step == 1 && self.global(at) < before {
            self.ir |= ti::GTW
        }
        self.register_from = self.register_from.max(at);
        self.wrap = self.wrap.max(at);
        self.slew = if self.offset == self.target {
            self.phase = self.speed;
            None
        } else {
            Some(at + 8)
        };
    }

    /// The first local time from `from` on at which a clock that lags by `behind` shows
    /// `value` NTUs.
    fn meets(from: u64, behind: u64, value: u64) -> u64 {
        let shown = (from + behind) % WRAP;
        if shown >> 3 == value {
            from
        } else {
            from + (value * 8 + WRAP - shown) % WRAP
        }
    }
    /// The difference to the local time of the clock that `source` selects.
    fn clock_offset(&self, source: u32) -> u64 {
        match source {
            1 => WRAP - self.ref_mark % WRAP,
            3 => self.offset,
            _ => 0,
        }
    }
    fn register_mark(&self) -> Option<u64> {
        let source = self.ocn >> 6 & 3;
        (source != 0).then(|| {
            Self::meets(
                self.register_from,
                self.clock_offset(source),
                u64::from(self.tmk & 0xffff),
            )
        })
    }
    /// The next crossing of the global time from 0xffff to 0.
    fn next_wrap(&self) -> Option<u64> {
        (self.started && matches!(self.level(), Some(0 | 2)))
            .then(|| self.wrap + WRAP - (self.wrap + self.offset) % WRAP)
    }
    /// Level 0 uses fixed cycle times instead of a trigger memory.
    fn fixed_marks(&self) -> [Option<u64>; 2] {
        let on = self.level() == Some(0) && self.started;
        let reminder = u64::from(self.ocf >> 8 & 127) * 0x200;
        [(0, reminder), (1, 0xff00)]
            .map(|(i, t)| (on && self.passed >> i & 1 == 0).then_some(self.ref_mark + t * 8))
    }
    fn initialization_watch(&self) -> Option<u64> {
        (self.scheduled() && self.started && self.sync == OUT && !self.frozen && !self.severe)
            .then_some(self.ref_mark + 0xffff * 8)
    }

    pub fn due(&self, now: u64) -> Option<u64> {
        self.level()?;
        self.local.rate?;
        if self.reload {
            return Some(now);
        }
        let window = self.window.as_ref().filter(|w| !w.sending).map(|w| w.end);
        let [reminder, watch] = self.fixed_marks();
        [
            self.mark,
            window.filter(|&end| end != u64::MAX),
            self.register_mark(),
            self.next_wrap(),
            self.slew,
            self.watchdog,
            self.initialization_watch(),
            reminder,
            watch,
        ]
        .into_iter()
        .flatten()
        .min()
        .and_then(|mark| self.local.when(mark))
        .map(|t| t.max(now))
    }

    /// Process everything up to `now`.
    pub fn step(&mut self, now: u64, bus: Bus, ram: &mut Ram) {
        while self.due(now) == Some(now) {
            let local = self.local.at(now);
            let reached = |mark: Option<u64>| mark.filter(|&m| m <= local);
            if self.reload {
                self.load(now, ram);
            } else if reached(self.slew).is_some() {
                self.approach(local);
            } else if let Some(mark) = reached(self.register_mark()) {
                self.register_from = mark + 8 - (mark + self.clock_offset(self.ocn >> 6 & 3)) % 8;
                if matches(self.tmk >> 16 & 127, self.cycle) {
                    self.ir |= ti::RTMI;
                    if self.ocn & on::RTIE != 0 {
                        self.pulses |= PULSE_MARK
                    }
                    if self.ocn & on::TMG != 0 {
                        self.finish_gap(now, bus);
                    }
                }
            } else if let Some(mark) = reached(self.next_wrap()) {
                self.wrap = mark + 1;
                self.ir |= ti::GTW;
            } else if reached(self.watchdog).is_some() {
                self.ir |= ti::AW;
                self.expired = true;
                self.fail(now);
            } else if (self.window.as_ref()).is_some_and(|w| !w.sending && w.end <= local) {
                // The bus was busy for the whole Tx enable window, or software cancelled the
                // message.
                let w = self.window.take().unwrap();
                if matches!(w.kind, SINGLE | CONTINUOUS) {
                    let (buffer, index) = w.slots[0];
                    let wanted = bus.pending >> buffer & 1 != 0 && self.error_level() < 2;
                    self.count(index, wanted, ram);
                }
            } else if reached(self.mark).is_some() {
                self.activate(now, bus, ram);
            } else if reached(self.initialization_watch()).is_some() {
                self.ir |= ti::IWT;
                self.frozen = true;
                self.request = None;
                self.mark = None;
            } else if reached(self.fixed_marks()[0]).is_some() {
                self.passed |= 1;
                self.ir |= ti::TTMI;
            } else {
                self.passed |= 2;
                self.ir |= ti::WT;
                self.fail(now);
            }
        }
    }

    fn finish_gap(&mut self, now: u64, bus: Bus) {
        if !self.gaps() || self.sync != IN_GAP || self.role < BACKUP {
            return;
        }
        self.ocn |= on::FGP;
        self.gap_finished = true;
        if self.gap_started && self.request.is_none() {
            self.request = Some(now + bus.bit - bus.sample);
        }
    }

    fn events_level(&self) -> bool {
        (self.events >> (self.select >> 4 & 3) & 1 != 0) != (self.ocf >> 26 & 1 != 0)
    }
    fn stop_level(&self) -> bool {
        (self.stops >> (self.select & 3) & 1 != 0) != (self.ocn & on::SWP != 0)
    }
    pub fn trigger_inputs(&self) -> u8 {
        let event = self.ocn & (on::GCS | on::ESCN) != 0;
        let stop = self.ocn >> 3 & 3 != 0;
        u8::from(event) << (self.select >> 4 & 3) | u8::from(stop) << (self.select & 3)
    }
    /// New levels of the event trigger and stop watch trigger inputs, one bit for each.
    pub fn trigger(&mut self, now: u64, events: u8, stops: u8, bus: Bus) {
        let before = (self.events_level(), self.stop_level());
        self.events = events;
        self.stops = stops;
        let after = (self.events_level(), self.stop_level());
        let local = self.local.at(now);
        let source = self.ocn >> 3 & 3;
        if !before.1 && after.1 && source != 0 && self.ir & ti::SWE == 0 {
            let value = ((local + self.clock_offset(source)) % WRAP) >> 3;
            self.cpt = (value as u32) << 16 | self.cycle;
            self.ir |= ti::SWE;
        }
        if before.0 && !after.0 && self.ocn & on::GCS != 0 {
            self.finish_gap(now, bus);
        }
        if !before.0 && after.0 && self.ocn & on::ESCN != 0 && self.role == MASTER && !self.aligned
        {
            self.aligned = true;
            self.align(((local - self.ref_mark) >> 3) as i64);
        }
    }
    /// RM0433 §56.4.18, synchronization to an external time schedule.
    fn align(&mut self, cycle_time: i64) {
        if !self.locked {
            return;
        }
        let difference = cycle_time - i64::from(self.gtp >> 16);
        if difference.abs() > 9 {
            self.locked = false;
            self.ir |= ti::CSM;
            return;
        }
        self.rto = difference as i32;
        // The trigger that the FSE waits for may be the one that the offset moves.
        self.reload = self.mark.is_some();
    }

    /// Returns whether the register exists.
    pub fn write(&mut self, now: u64, o: u32, v: u32, open: bool, bus: Bus) -> bool {
        let set = |reg: &mut u32, mask: u32| {
            if open {
                *reg = v & mask
            }
        };
        match o {
            0x100 => set(&mut self.memory, 0x7f_fffc),
            0x104 => set(&mut self.reference, 0xdfff_ffff),
            0x108 => set(&mut self.ocf, 0x07ff_fffb),
            0x10c => set(&mut self.mlm, 0x0fff_0fff),
            0x110 => {
                if open && self.elt() {
                    self.turcf = self.turcf & !(1 << 31) | v & 1 << 31;
                } else if open {
                    self.turcf = v & 0xbfff_ffff;
                    self.nav = self.nc();
                } else if self.ocf >> 15 & 1 != 0 && !self.wait_clock {
                    self.turcf = self.turcf & 0xffff_0000 | v & 0xffff;
                }
                self.set_rate(now);
            }
            0x114 => self.operate(now, v, bus),
            0x118 => {
                let phase = self.ocn & on::ESCN != 0 || self.locked;
                let fixed =
                    if phase { 0xffff_0000 } else { 0 } | if self.wait_time { 0xffff } else { 0 };
                self.gtp = self.gtp & fixed | v & !fixed;
            }
            0x11c => {
                self.tmk = v & 0x7f_ffff;
                self.register_from = self.local.at(now);
            }
            0x120 => {
                let cleared = self.ir & v;
                self.ir &= !v;
                if cleared & ti::IWT != 0 && self.frozen {
                    self.restart(self.local.at(now));
                }
            }
            0x124 => self.ie = v & ti::ALL,
            0x128 => self.ils = v & ti::ALL,
            0x12c..=0x140 => {}
            0x300 => self.select = v & 0x33,
            _ => return false,
        }
        true
    }
    fn operate(&mut self, now: u64, v: u32, bus: Bus) {
        let old = self.ocn;
        let limited = if self.gaps() { 0 } else { on::TMG | on::GCS };
        self.ocn = old & !on::PLAIN | v & on::PLAIN & !limited;
        if self.level() == Some(0) {
            self.ocn &= !on::TTIE
        }
        if (old ^ self.ocn) & 0xc0 != 0 {
            self.register_from = self.local.at(now);
        }
        let master = self.role == MASTER;
        if v & on::NIG != 0 && master && self.gaps() {
            self.ocn |= on::NIG
        }
        if v & on::FGP != 0 {
            self.finish_gap(now, bus)
        }
        if self.ocn & !old & on::ESCN != 0 {
            self.locked = true
        } else if self.ocn & on::ESCN == 0 {
            self.locked = false
        }
        let external = master && self.ocf >> 15 & 1 != 0 && self.level() != Some(1);
        self.wait_clock |= external && v & on::ECS != 0;
        self.wait_time |= external && v & on::SGT != 0;
    }
    pub fn read(&mut self, now: u64, o: u32) -> Option<u32> {
        let local = self.local.at(now);
        let ntu = |t: u64| ((t % WRAP) >> 3) as u32;
        Some(match o {
            0x100 => self.memory,
            0x104 => self.reference,
            0x108 => self.ocf,
            0x10c => self.mlm,
            0x110 => self.turcf,
            0x114 => self.ocn,
            0x118 => self.gtp,
            0x11c => self.tmk,
            0x120 => self.ir,
            0x124 => self.ie,
            0x128 => self.ils,
            0x12c => {
                // Reading this register serves the application watchdog.
                if self.watchdog.is_some() {
                    self.watchdog = Some(local + u64::from(self.ocf >> 16 & 255) * 256 * 8);
                }
                self.status()
            }
            0x130 => self.nav,
            0x134 => {
                let global = if self.level() == Some(1) {
                    local
                } else {
                    self.global(local)
                };
                ntu(global) << 16 | ntu(local)
            }
            0x138 => self.cycle << 16 | ntu(local - self.ref_mark),
            0x13c => self.cpt,
            0x140 => self.csm,
            0x300 => self.select,
            _ => return None,
        })
    }
    fn status(&self) -> u32 {
        let synced = matches!(self.level(), Some(0 | 2));
        let offset = if self.potential_master() {
            self.offset_value()
        } else {
            self.initial_offset()
        };
        let flag = |on: bool, bit: u32| u32::from(on) << bit;
        flag(self.locked, 31)
            | flag(self.wait_clock, 30)
            | flag(self.expired, 29)
            | flag(self.gap, 28)
            | flag(self.gap_started, 27)
            | self.priority << 24
            | flag(self.gap_finished, 23)
            | flag(self.wait_time, 22)
            | u32::from(offset as i8 as u8) << 8
            | flag(self.speed || !synced, 7)
            | flag(self.phase && self.speed && synced, 6)
            | self.sync << 4
            | self.role << 2
            | self.error_level()
    }
    /// Requests for interrupt lines 0 and 1.
    pub fn irqs(&self) -> [bool; 2] {
        let active = self.ir & self.ie;
        [active & !self.ils != 0, active & self.ils != 0]
    }
}
