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
    fn tracks(self, tx: Self, bits: &[bool]) -> bool {
        let mut delta = self.delay as i128 + tx.delay as i128;
        for (i, &v) in bits.iter().enumerate() {
            if i > 0 && v && !bits[i - 1] {
                delta -= delta.clamp(-(self.sjw as i128), self.sjw as i128)
            }
            if !(1..=tx.bit as i128).contains(&(delta + self.sample as i128)) {
                return false;
            }
            delta += self.bit as i128 - tx.bit as i128;
        }
        true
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
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Port {
    timing: Timing,
    silent: bool,
    enabled: bool,
    retry: bool,
    passive: bool,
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
        });
        id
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
        if self.ports.get(id).is_none_or(|p| p.silent || !p.enabled)
            || self.queue.len() >= 4096
            || self.queue.contains_key(&(at, id))
        {
            return Err("CAN node unavailable or queue full");
        }
        self.queue.insert((at, id), f);
        Ok(())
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
                if f != &frame || !self.ports[id].timing.tracks(tx, &bits) {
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
            if p.timing.tracks(tx, &bits) {
                receivers.push(id);
                ack |= !p.silent
            } else if !p.silent && !p.passive {
                fault.get_or_insert(Fault::Stuff);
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
        let n = bits.len() as u64;
        let length = match fault {
            None => n,
            Some(Fault::Ack) => n - 8 + 14,
            Some(_) => n - 10 + 14,
        };
        let end = start + length * tx.bit;
        self.idle = end + 3 * tx.bit;
        let e = Event {
            start,
            end,
            frame,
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
