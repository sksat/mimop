//! Deterministic CAN wire. Time is in the caller's integer clock domain.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Node = usize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanFrame {
    pub id: u32,
    #[serde(default)]
    pub extended: bool,
    #[serde(default)]
    pub remote: bool,
    #[serde(default)]
    pub fd: bool,
    #[serde(default)]
    pub brs: bool,
    #[serde(default)]
    pub esi: bool,
    pub dlc: u8,
    #[serde(default)]
    pub data: Vec<u8>,
}

impl CanFrame {
    pub fn data(id: u32, extended: bool, data: &[u8]) -> Result<Self, &'static str> {
        let f = Self {
            id,
            extended,
            remote: false,
            fd: false,
            brs: false,
            esi: false,
            dlc: data.len() as u8,
            data: data.to_vec(),
        };
        f.validate()?;
        Ok(f)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        let sizes = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64];
        if self.id >= 1 << if self.extended { 29 } else { 11 }
            || self.dlc > 15
            || (!self.fd && (self.brs || self.esi || self.dlc > 8))
            || self.remote && self.fd
            || self.data.len()
                != if self.remote {
                    0
                } else {
                    sizes[self.dlc as usize]
                }
        {
            return Err("invalid CAN identifier, flags or DLC");
        }
        Ok(())
    }
    /// Pack SRR/IDE between the base and extended identifiers.
    pub fn priority(&self) -> u32 {
        if self.extended {
            (self.id >> 18) << 21 | 3 << 19 | (self.id & 0x3ffff) << 1 | self.remote as u32
        } else {
            self.id << 21 | (self.remote as u32) << 20
        }
    }
    /// Classical CAN, SOF through EOF, with a dominant ACK slot.
    pub fn bits(&self) -> Vec<bool> {
        let mut raw = Vec::with_capacity(128);
        let mut push = |word: u32, n: u8| raw.extend((0..n).rev().map(|i| word >> i & 1 != 0));
        push(0, 1);
        if self.extended {
            push(self.priority(), 32);
            push(0, 2)
        } else {
            push(self.priority() >> 19, 13);
            push(0, 1)
        }
        push(self.dlc.into(), 4);
        for &v in &self.data {
            push(v.into(), 8)
        }
        let mut crc = 0u16;
        for &v in &raw {
            let feedback = (crc >> 14 != 0) ^ v;
            crc = (crc << 1) & 0x7fff;
            if feedback {
                crc ^= 0x4599
            }
        }
        raw.extend((0..15).rev().map(|i| crc >> i & 1 != 0));
        let mut out = Vec::with_capacity(150);
        let mut run = 0;
        for v in raw {
            run = if out.last() == Some(&v) { run + 1 } else { 1 };
            out.push(v);
            if run == 5 {
                out.push(!v);
                run = 1;
            }
        }
        out.extend([true, false]);
        out.extend([true; 8]);
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timing {
    pub bit: u64,
    pub sample: u64,
    pub sjw: u64,
    pub delay: u64,
}
impl Timing {
    pub fn new(bit: u64) -> Self {
        assert!(bit > 0);
        Self {
            bit,
            sample: bit - bit / 4,
            sjw: bit / 8,
            delay: 0,
        }
    }
    fn mismatch(self, tx: Self, bits: &[bool]) -> Option<usize> {
        let mut delta = self.delay as i128 + tx.delay as i128;
        for (i, &v) in bits.iter().enumerate() {
            if i > 0 && v && !bits[i - 1] {
                delta -= delta.clamp(-(self.sjw as i128), self.sjw as i128)
            }
            if !(1..=tx.bit as i128).contains(&(delta + self.sample as i128)) {
                return Some(i + 1);
            }
            delta += self.bit as i128 - tx.bit as i128;
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Fault {
    Stuff = 1,
    Form,
    Ack,
    Recessive,
    Dominant,
    Crc,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Start,
    Delivered,
    Error(Fault),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub start: u64,
    pub end: u64,
    pub frame: CanFrame,
    pub kind: Kind,
    pub transmitters: Vec<Node>,
    pub lost: Vec<Node>,
    pub receivers: Vec<Node>,
    pub retries: Vec<Node>,
    /// Bits up to the error flag, including the offending bit.
    pub error_after: Option<usize>,
    pub passive_flag: bool,
}
impl Event {
    pub fn levels(&self) -> Vec<bool> {
        let mut bits = self.frame.bits();
        if let Some(k) = self.error_after {
            let ack = k == bits.len() - 8;
            bits.truncate(k);
            if let Some(last) = bits.last_mut() {
                *last = ack
            }
            bits.extend([self.passive_flag; 6]);
            bits.extend([true; 8]);
        }
        bits
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Port {
    timing: Timing,
    silent: bool,
    enabled: bool,
    retry: bool,
    passive: bool,
    source: bool,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct CanBus {
    ports: Vec<Port>,
    queue: BTreeMap<(u64, Node), CanFrame>,
    flight: Option<Event>,
    idle: u64,
    fault: Option<Fault>,
}
impl CanBus {
    pub fn attach(&mut self, timing: Timing, silent: bool) -> Node {
        let id = self.ports.len();
        self.ports.push(Port {
            timing,
            silent,
            enabled: true,
            retry: false,
            passive: false,
            source: false,
        });
        id
    }
    /// The node outside the boards that sends at this bit time. It is one node for all
    /// frames, so they do not acknowledge each other, unless frames start together.
    pub fn source(&mut self, bit: u64, at: u64) -> Node {
        let free = self.ports.iter().enumerate().position(|(id, p)| {
            p.source && p.timing == Timing::new(bit) && !self.queue.contains_key(&(at, id))
        });
        free.unwrap_or_else(|| {
            let id = self.attach(Timing::new(bit), false);
            self.ports[id].source = true;
            id
        })
    }
    pub fn configure(
        &mut self,
        id: Node,
        timing: Timing,
        silent: bool,
        enabled: bool,
        passive: bool,
    ) {
        let p = &mut self.ports[id];
        p.timing = timing;
        p.silent = silent;
        p.enabled = enabled;
        p.passive = passive;
        if silent || !enabled {
            self.cancel(id)
        }
    }
    pub fn cancel(&mut self, id: Node) {
        self.queue.retain(|&(_, n), _| n != id)
    }
    pub fn fault_next(&mut self, f: Fault) {
        self.fault = Some(f)
    }
    pub fn inject(&mut self, id: Node, at: u64, f: CanFrame) -> Result<(), &'static str> {
        f.validate()?;
        if f.fd {
            return Err("CAN FD wire encoding requires FDCAN");
        }
        if self.ports.get(id).is_none_or(|p| {
            p.silent
                || !p.enabled
                || p.timing.bit == 0
                || p.timing.bit > (u64::MAX - at.max(self.idle)) / 180
        }) || self.queue.len() >= 4096
            || self.queue.contains_key(&(at, id))
        {
            return Err("CAN node unavailable or queue full");
        }
        self.queue.insert((at, id), f);
        Ok(())
    }
    pub fn idle_at(&self) -> u64 {
        self.idle
    }
    pub fn valid(&self, count: usize) -> bool {
        self.ports.len() == count
            && self
                .ports
                .iter()
                .all(|p| p.timing.bit > 0 && p.timing.sample <= p.timing.bit)
            && self.queue.len() <= 4096
            && self
                .queue
                .iter()
                .all(|(&(_, id), f)| id < count && !f.fd && f.validate().is_ok())
            && self.flight.as_ref().is_none_or(|e| {
                e.end >= e.start && e.end <= self.idle && !e.frame.fd && e.frame.validate().is_ok()
            })
    }
    pub fn next_event(&self) -> Option<u64> {
        self.flight.as_ref().map(|e| e.end).or_else(|| {
            self.queue
                .first_key_value()
                .map(|(&(at, _), _)| at.max(self.idle))
        })
    }
    pub fn run_until(&mut self, t: u64) -> Vec<Event> {
        let mut events = vec![];
        while self.next_event().is_some_and(|at| at <= t) {
            events.push(self.step_one().unwrap())
        }
        events
    }
    pub fn step_one(&mut self) -> Option<Event> {
        if let Some(e) = self.flight.take() {
            return Some(e);
        }
        let start = self.next_event()?;
        let mut requests = BTreeMap::new();
        for (&(t, id), f) in &self.queue {
            if t > start {
                break;
            }
            requests.entry(id).or_insert((t, f));
        }
        let (&winner, &(_, frame)) = requests.iter().min_by_key(|(_, (_, f))| f.priority())?;
        let frame = frame.clone();
        let tx = self.ports[winner].timing;
        let bits = frame.bits();
        let mut fault = self.fault.take();
        let mut first = bits.len() - 10;
        let mut transmitters = vec![];
        let mut lost = vec![];
        let mut retries = vec![];
        let mut remove = vec![];
        for (id, (t, f)) in requests {
            if f.priority() != frame.priority() {
                lost.push(id);
                if self.ports[id].retry {
                    retries.push(id);
                    continue;
                }
            } else {
                transmitters.push(id);
                let different = (f != &frame)
                    .then(|| {
                        bits.iter()
                            .zip(f.bits())
                            .position(|(&a, b)| a != b)
                            .map(|i| i + 1)
                    })
                    .flatten();
                if let Some(k) = different.or_else(|| self.ports[id].timing.mismatch(tx, &bits)) {
                    first = first.min(k);
                    fault = Some(Fault::Recessive)
                }
            }
            remove.push((t, id));
        }
        let mut receivers = vec![];
        let mut ack = false;
        for (id, p) in self.ports.iter().enumerate() {
            if !p.enabled || transmitters.contains(&id) {
                continue;
            }
            if let Some(k) = p.timing.mismatch(tx, &bits) {
                if !p.silent && !p.passive {
                    first = first.min(k);
                    fault.get_or_insert(Fault::Stuff);
                }
            } else {
                receivers.push(id);
                ack |= !p.silent;
            }
        }
        if !ack {
            fault.get_or_insert(Fault::Ack);
        }
        for key in remove {
            if fault.is_some() && self.ports[key.1].retry && transmitters.contains(&key.1) {
                retries.push(key.1)
            } else {
                self.queue.remove(&key);
            }
        }
        let error_after = fault.map(|f| {
            if f == Fault::Ack {
                bits.len() - 8
            } else {
                first
            }
        });
        let passive_flag =
            fault == Some(Fault::Ack) && transmitters.iter().all(|&i| self.ports[i].passive);
        let length = error_after.map_or(bits.len(), |i| i + 14) as u64;
        let end = start + length * tx.bit;
        self.idle = end + 3 * tx.bit;
        let e = Event {
            start,
            end,
            frame,
            error_after,
            passive_flag,
            transmitters,
            lost,
            receivers,
            retries,
            kind: Kind::Start,
        };
        self.flight = Some(e.clone());
        self.flight.as_mut().unwrap().kind = fault.map_or(Kind::Delivered, Kind::Error);
        Some(e)
    }
    pub fn set_retry(&mut self, node: Node, retry: bool) {
        self.ports[node].retry = retry
    }
}

impl CanBus {
    /// Pause a private wire while its peripheral clock is stopped.
    pub fn shift(&mut self, delta: u64) {
        self.idle += delta;
        if let Some(e) = &mut self.flight {
            e.start += delta;
            e.end += delta;
        }
        self.queue = std::mem::take(&mut self.queue)
            .into_iter()
            .map(|((t, id), f)| ((t + delta, id), f))
            .collect();
    }
}

pub trait CanHost {
    fn connect(&mut self, controller: usize) -> Result<(), &'static str>;
    fn port(&mut self, controller: usize) -> PortState;
    fn observe(&mut self, controller: usize, node: Node, event: &Event);
    fn send(&mut self, controller: usize, frame: CanFrame) -> Result<(), &'static str>;
    fn acknowledge(&mut self, controller: usize, on: bool) -> Result<(), &'static str>;
    fn take(&mut self, controller: usize) -> Option<Event>;
}

pub struct PortState {
    pub timing: Timing,
    pub enabled: bool,
    pub silent: bool,
    pub passive: bool,
    pub request: Option<CanFrame>,
}

#[derive(Default, Clone)]
struct Phase {
    at: u64,
    remainder: u64,
    hz: u64,
}
const PS: u64 = 1_000_000_000_000;
/// A node that nobody acknowledges retries for as long as the run lasts.
const MAX_EVENTS: usize = 1 << 20;

#[derive(Default)]
pub struct CanSession {
    pub bus: CanBus,
    boards: Vec<Box<dyn crate::SessionBoard>>,
    phases: Vec<Phase>,
    links: Vec<(usize, usize, Node)>,
}
pub struct Checkpoint {
    bus: CanBus,
    phases: Vec<Phase>,
    boards: Vec<Vec<u8>>,
    links: Vec<(usize, usize, Node)>,
}
impl CanSession {
    /// Controller indices are zero-based. A session represents one physical cable.
    pub fn add(
        &mut self,
        mut board: Box<dyn crate::SessionBoard>,
        controllers: &[usize],
    ) -> Result<(), &'static str> {
        let host = board.can().ok_or("board has no CAN controller")?;
        for &n in controllers {
            host.connect(n)?
        }
        for &n in controllers {
            self.links
                .push((self.boards.len(), n, self.bus.attach(Timing::new(1), true)))
        }
        self.boards.push(board);
        self.phases.push(Phase::default());
        Ok(())
    }
    pub fn save_state(&self) -> Result<Checkpoint, crate::state::StateError> {
        Ok(Checkpoint {
            bus: self.bus.clone(),
            phases: self.phases.clone(),
            links: self.links.clone(),
            boards: self
                .boards
                .iter()
                .map(|b| b.save_state())
                .collect::<Result<_, _>>()?,
        })
    }
    pub fn restore_state(&mut self, state: &Checkpoint) -> Result<(), crate::state::StateError> {
        if self.links != state.links || self.boards.len() != state.boards.len() {
            return Err(crate::state::StateError::InvalidState(
                "CAN topology".into(),
            ));
        }
        let old = self.save_state()?;
        for i in 0..self.boards.len() {
            if let Err(e) = self.boards[i].restore_state(&state.boards[i]) {
                for (board, data) in self.boards.iter_mut().zip(old.boards).take(i) {
                    board.restore_state(&data)?
                }
                return Err(e);
            }
        }
        self.phases.clone_from(&state.phases);
        self.bus.clone_from(&state.bus);
        Ok(())
    }
    fn next(&self) -> Option<u64> {
        self.phases
            .iter()
            .map(|p| p.at)
            .chain(self.bus.next_event())
            .min()
    }
    /// Shared deadlines precede CPU boundaries. Equal CPU times use board insertion order.
    pub fn step_one(&mut self) -> Result<Option<Event>, String> {
        let at = self.next().ok_or("empty CAN session")?;
        if self.bus.flight.is_none() && at >= self.bus.idle {
            for &(i, n, id) in &self.links {
                let board = &mut self.boards[i];
                let hz = board.sys_clk_hz().max(1);
                let scale = |t: u64| ((t as u128 * PS as u128).div_ceil(hz as u128)) as u64;
                let p = board.can().unwrap().port(n);
                let t = p.timing;
                self.bus.configure(
                    id,
                    Timing {
                        bit: scale(t.bit),
                        sample: scale(t.sample),
                        sjw: scale(t.sjw),
                        delay: scale(t.delay),
                    },
                    p.silent,
                    p.enabled,
                    p.passive,
                );
                if let Some(f) = p.request {
                    self.bus.inject(id, at, f)?
                }
            }
        }
        if self.bus.next_event() == Some(at) {
            let e = self.bus.step_one().unwrap();
            for &(i, n, id) in &self.links {
                let board = &mut self.boards[i];
                let mut local = e.clone();
                local.start = board.current_tick().0;
                local.end = local.start
                    + ((e.end - e.start) as u128 * board.sys_clk_hz() as u128).div_ceil(PS as u128)
                        as u64;
                board.can().unwrap().observe(n, id, &local);
            }
            return Ok(Some(e));
        }
        for (p, b) in self.phases.iter_mut().zip(&mut self.boards) {
            if p.at != at {
                continue;
            }
            let hz = b.sys_clk_hz().max(1);
            if hz != p.hz {
                p.remainder = (p.remainder as u128 * hz as u128 / p.hz.max(1) as u128) as u64;
                p.hz = hz
            }
            let before = b.current_tick();
            if !b.step_one() || b.current_tick() <= before {
                return Err(format!(
                    "{} at {:?}: {:?}",
                    b.board_name(),
                    before,
                    b.halt_reason()
                ));
            }
            let elapsed =
                (b.current_tick().0 - before.0) as u128 * PS as u128 + p.remainder as u128;
            p.at += (elapsed / hz as u128) as u64;
            p.remainder = (elapsed % hz as u128) as u64;
        }
        Ok(None)
    }
    /// Inclusive limit in picoseconds.
    pub fn run_until(&mut self, limit: u64) -> Result<Vec<Event>, String> {
        let mut events = Vec::new();
        while self.next().is_some_and(|at| at <= limit) {
            if let Some(e) = self.step_one()? {
                if events.len() == MAX_EVENTS {
                    return Err(format!(
                        "more than {MAX_EVENTS} CAN events before the limit"
                    ));
                }
                events.push(e)
            }
        }
        Ok(events)
    }
}

/// CAN_RX in picoseconds, generated only on request from the session monitor.
pub fn vcd(trace: &[Event]) -> String {
    use std::fmt::Write;
    let mut out = String::from(
        "$timescale 1ps $end\n$scope module can $end\n$var wire 1 ! can_rx $end\n$upscope $end\n$enddefinitions $end\n#0\n1!\n",
    );
    for e in trace.iter().filter(|e| e.kind != Kind::Start) {
        let bits = e.levels();
        let bit = (e.end - e.start) / bits.len() as u64;
        let mut last = true;
        for (i, v) in bits.into_iter().enumerate() {
            if v != last {
                writeln!(out, "#{}\n{}!", e.start + bit * i as u64, v as u8).unwrap();
                last = v;
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanInput {
    #[serde(default)]
    pub controller: usize,
    #[serde(flatten)]
    pub action: Command,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    Send(CanFrame),
    Ack(bool),
    Expect(CanFrame),
}
impl CanInput {
    pub fn validate(&self) -> Result<(), &'static str> {
        if let Command::Send(f) | Command::Expect(f) = &self.action {
            f.validate()?;
            if f.fd {
                return Err("CAN FD wire encoding requires FDCAN");
            }
        }
        Ok(())
    }
    pub fn apply(&self, host: &mut dyn CanHost) -> Result<(), String> {
        let n = self.controller;
        match &self.action {
            Command::Ack(on) => host.acknowledge(n, *on)?,
            Command::Send(f) => host.send(n, f.clone())?,
            Command::Expect(f) => {
                let got = host.take(n);
                if got
                    .as_ref()
                    .is_none_or(|e| e.kind != Kind::Delivered || e.frame != *f)
                {
                    return Err(format!("expected CAN frame {f:?}, got {got:?}"));
                }
            }
        }
        Ok(())
    }
}
