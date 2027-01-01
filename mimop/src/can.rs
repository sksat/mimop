//! Deterministic CAN wire. Time is in the caller's integer clock domain.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::num::NonZeroU32;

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

/// Bytes of data for each DLC of a CAN FD frame.
const SIZES: [usize; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64];

impl CanFrame {
    /// The DLC of `length` bytes, or `None` for a length that no frame has.
    pub fn dlc_for(length: usize) -> Option<u8> {
        SIZES.iter().position(|&n| n == length).map(|n| n as u8)
    }
    /// A CAN FD frame, with a higher bit rate for the data if `brs` is set.
    pub fn fd(id: u32, extended: bool, brs: bool, data: &[u8]) -> Result<Self, &'static str> {
        let f = Self {
            id,
            extended,
            remote: false,
            fd: true,
            brs,
            esi: false,
            dlc: Self::dlc_for(data.len()).ok_or("invalid CAN FD data length")?,
            data: data.to_vec(),
        };
        f.validate()?;
        Ok(f)
    }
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
        if self.id >= 1 << if self.extended { 29 } else { 11 }
            || self.dlc > 15
            || (!self.fd && (self.brs || self.esi))
            || self.remote && self.fd
            || self.data.len()
                != if self.remote {
                    0
                } else if self.fd {
                    SIZES[self.dlc as usize]
                } else {
                    // ISO 11898-1: codes above 8 also mean eight bytes.
                    self.dlc.min(8).into()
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
    /// SOF through EOF, with a dominant ACK slot.
    pub fn bits(&self) -> Vec<bool> {
        self.encode(true, false).bits
    }
    /// ISO 11898-1:2015 §10.4 and §10.5. Without `iso`, the CRC starts at zero and has no
    /// stuff count, as in the Bosch specification 1.0.
    fn encode(&self, iso: bool, reserved: bool) -> Wire {
        let mut raw = Vec::with_capacity(640);
        let mut push = |word: u32, n: u8| raw.extend((0..n).rev().map(|i| word >> i & 1 != 0));
        push(0, 1);
        if self.extended {
            push(self.priority(), 32);
        } else {
            push(self.priority() >> 19, 13);
        }
        let fdf = if self.extended { 33 } else { 14 };
        push(self.fd.into(), 1);
        if self.fd {
            push(reserved.into(), 1);
            push(self.brs.into(), 1);
            push(self.esi.into(), 1);
        } else if self.extended {
            push(0, 1);
        }
        push(self.dlc.into(), 4);
        for &v in &self.data {
            push(v.into(), 8)
        }
        if !self.fd {
            raw.extend(crc(&raw, 15, 0x4599, 0));
        }
        let mut bits = Vec::with_capacity(raw.len() * 5 / 4 + 40);
        let mut position = [0; 2];
        let mut stuffed = 0;
        let mut run = 0;
        for (i, &v) in raw.iter().enumerate() {
            if i == fdf || i == fdf + 2 {
                position[usize::from(i != fdf)] = bits.len();
            }
            run = if bits.last() == Some(&v) { run + 1 } else { 1 };
            bits.push(v);
            // The fixed stuff bit before the CRC field replaces a stuff bit due there.
            if run == 5 && !(self.fd && i + 1 == raw.len()) {
                bits.push(!v);
                stuffed += 1;
                run = 1;
            }
        }
        if self.fd {
            let mut covered = bits.clone();
            if iso {
                let n = stuffed % 8;
                let gray: u32 = n ^ n >> 1;
                let count = (gray << 1) | (gray.count_ones() % 2);
                covered.extend((0..4).rev().map(|i| count >> i & 1 != 0));
            }
            let (width, polynomial) = if self.data.len() > 16 {
                (21, 0x102899)
            } else {
                (17, 0x1685b)
            };
            let init = u32::from(iso) << (width - 1);
            let sum = crc(&covered, width, polynomial, init);
            covered.extend(sum);
            for (i, v) in covered.split_off(bits.len()).into_iter().enumerate() {
                if i % 4 == 0 {
                    bits.push(!bits[bits.len() - 1]);
                }
                bits.push(v);
            }
        }
        let delimiter = bits.len();
        bits.extend([true, false]);
        bits.extend([true; 8]);
        Wire {
            bits,
            fdf: position[0],
            fast: (self.fd && self.brs).then_some((position[1], delimiter)),
            delimiter,
        }
    }
}

fn crc(bits: &[bool], width: u32, polynomial: u32, init: u32) -> Vec<bool> {
    let mut crc = init;
    for &v in bits {
        let feedback = (crc >> (width - 1) & 1 != 0) ^ v;
        crc = crc << 1 & ((1 << width) - 1);
        if feedback {
            crc ^= polynomial
        }
    }
    (0..width).rev().map(|i| crc >> i & 1 != 0).collect()
}

/// The bits of one frame, with the places where its format and bit rate change.
struct Wire {
    bits: Vec<bool>,
    fdf: usize,
    /// The BRS bit and the CRC delimiter. The rate changes at their sample points.
    fast: Option<(usize, usize)>,
    delimiter: usize,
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
    /// A bit rate in picoseconds. Without a `sample` point in permille of the bit, this is the
    /// default of the Linux drivers.
    pub fn from_rate(rate: NonZeroU32, sample: Option<u16>) -> Self {
        let rate = rate.get();
        let sample = sample.unwrap_or(match rate {
            0..=500_000 => 875,
            500_001..=800_000 => 800,
            _ => 750,
        });
        let t = Self::new(PS / u64::from(rate));
        Self {
            sample: t.bit * u64::from(sample) / 1000,
            ..t
        }
    }
}

/// The CAN FD settings of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fd {
    /// Bit timing between the BRS bit and the CRC delimiter.
    pub data: Timing,
    /// The frame format of ISO 11898-1:2015 instead of the Bosch specification 1.0.
    pub iso: bool,
    /// Whether a recessive bit after FDF stops reception instead of being an error.
    pub exceptions: bool,
}

#[derive(Clone, Copy)]
struct Speed {
    nominal: Timing,
    data: Timing,
}
impl Speed {
    /// Length and sample point of a bit.
    fn bit(self, i: usize, wire: &Wire) -> (u64, u64) {
        let (n, d) = (self.nominal, self.data);
        match wire.fast {
            Some((brs, _)) if i == brs => (n.sample + d.bit - d.sample, n.sample),
            Some((_, end)) if i == end => (d.sample + n.bit - n.sample, d.sample),
            Some((brs, end)) if i > brs && i < end => (d.bit, d.sample),
            _ => (n.bit, n.sample),
        }
    }
    /// The first bit that a node with these settings reads at the wrong place, as a count
    /// of bits that includes it.
    fn mismatch(self, tx: Self, wire: &Wire) -> Option<usize> {
        let mut delta = self.nominal.delay as i128 + tx.nominal.delay as i128;
        for (i, &v) in wire.bits.iter().enumerate() {
            let fast = wire.fast.is_some_and(|(brs, end)| i > brs && i <= end);
            let sjw = if fast { self.data } else { self.nominal }.sjw as i128;
            if i > 0 && !v && wire.bits[i - 1] {
                delta -= delta.clamp(-sjw, sjw)
            }
            let (length, sample) = self.bit(i, wire);
            let (sent, _) = tx.bit(i, wire);
            if !(1..=sent as i128).contains(&(delta + sample as i128)) {
                return Some(i + 1);
            }
            delta += length as i128 - sent as i128;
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
    /// Bit timing of the transmitter.
    pub timing: Timing,
    pub fd: Option<Fd>,
    /// The bit after FDF is recessive, which CAN FD reserves for later formats.
    pub reserved: bool,
}
impl Event {
    fn wire(&self) -> Wire {
        self.frame
            .encode(self.fd.is_none_or(|fd| fd.iso), self.reserved)
    }
    pub fn levels(&self) -> Vec<bool> {
        self.waveform().into_iter().map(|(_, v)| v).collect()
    }
    /// Length and level of each bit, with the error flag and its delimiter.
    pub fn waveform(&self) -> Vec<(u64, bool)> {
        let wire = self.wire();
        let n = self.timing;
        let speed = Speed {
            nominal: n,
            data: self.fd.map_or(n, |fd| fd.data),
        };
        let mut out: Vec<_> = (wire.bits.iter().enumerate())
            .map(|(i, &v)| (speed.bit(i, &wire).0, v))
            .collect();
        if let Some(k) = self.error_after {
            out.truncate(k);
            if let Some((length, level)) = out.last_mut() {
                *level = k >= wire.delimiter + 2;
                // An error ends the data phase at the sample point of the bit.
                if let Some((brs, end)) = wire.fast
                    && (brs + 1..=end).contains(&k)
                {
                    *length = speed.bit(k - 1, &wire).1 + n.bit - n.sample;
                }
            }
            out.extend([(n.bit, self.passive_flag); 6]);
            out.extend([(n.bit, true); 8]);
        }
        out
    }
    /// Whether the frame ended after its bit rate switch.
    pub fn in_data_phase(&self) -> bool {
        let wire = self.wire();
        wire.fast
            .is_some_and(|(brs, _)| self.error_after.is_none_or(|k| k > brs + 1))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Port {
    timing: Timing,
    fd: Option<Fd>,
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
    reserved: bool,
}
/// More bits than the longest frame and its error flag.
pub const MAX_BITS: u64 = 1000;
impl CanBus {
    pub fn attach(&mut self, timing: Timing, silent: bool) -> Node {
        let id = self.ports.len();
        self.ports.push(Port {
            timing,
            fd: None,
            silent,
            enabled: true,
            retry: false,
            passive: false,
            source: false,
        });
        id
    }
    /// The node outside the boards that sends with these timings. It is one node for all
    /// frames, so they do not acknowledge each other, unless frames start together.
    pub fn source(&mut self, timing: Timing, data: Timing, at: u64) -> Node {
        let fd = Fd {
            data,
            iso: true,
            exceptions: true,
        };
        let free = self.ports.iter().enumerate().position(|(id, p)| {
            p.source
                && p.timing == timing
                && p.fd == Some(fd)
                && !self.queue.contains_key(&(at, id))
        });
        free.unwrap_or_else(|| {
            let id = self.attach(timing, false);
            self.ports[id].source = true;
            self.ports[id].fd = Some(fd);
            id
        })
    }
    /// Without settings, the node answers CAN FD frames with an error flag.
    pub fn set_fd(&mut self, id: Node, fd: Option<Fd>) {
        self.ports[id].fd = fd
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
    /// Send the bit after FDF of the next CAN FD frame recessive.
    pub fn reserve_next(&mut self) {
        self.reserved = true
    }
    pub fn inject(&mut self, id: Node, at: u64, f: CanFrame) -> Result<(), &'static str> {
        f.validate()?;
        if f.fd && self.ports.get(id).is_some_and(|p| p.fd.is_none()) {
            return Err("CAN FD frames need a CAN FD controller");
        }
        if self.ports.get(id).is_none_or(|p| {
            p.silent
                || !p.enabled
                || p.timing.bit == 0
                || p.timing.bit > (u64::MAX - at.max(self.idle)) / MAX_BITS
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
                .flat_map(|p| [Some(p.timing), p.fd.map(|fd| fd.data)])
                .flatten()
                .all(|t| t.bit > 0 && t.sample <= t.bit)
            && self.queue.len() <= 4096
            && self.queue.iter().all(|(&(_, id), f)| {
                id < count && f.validate().is_ok() && (!f.fd || self.ports[id].fd.is_some())
            })
            && self.flight.as_ref().is_none_or(|e| {
                e.end >= e.start && e.end <= self.idle && e.frame.validate().is_ok()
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
        let speed = |p: &Port| Speed {
            nominal: p.timing,
            data: p.fd.map_or(p.timing, |fd| fd.data),
        };
        let fd = self.ports[winner].fd;
        let iso = |p: &Port| p.fd.is_none_or(|fd| fd.iso);
        let tx = speed(&self.ports[winner]);
        let reserved = frame.fd && std::mem::take(&mut self.reserved);
        let wire = frame.encode(iso(&self.ports[winner]), reserved);
        let mut fault = self.fault.take();
        let mut first = match fault {
            // Receivers report a CRC error after the ACK delimiter.
            Some(Fault::Crc) => wire.delimiter + 3,
            _ => wire.delimiter,
        };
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
                let other = iso(&self.ports[id]);
                let different = (f != &frame || other != iso(&self.ports[winner]))
                    .then(|| {
                        wire.bits
                            .iter()
                            .zip(f.encode(other, reserved).bits)
                            .position(|(&a, b)| a != b)
                            .map(|i| i + 1)
                    })
                    .flatten();
                if let Some(k) = different.or_else(|| speed(&self.ports[id]).mismatch(tx, &wire)) {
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
            let problem = if frame.fd && p.fd.is_none() {
                Some((wire.fdf + 1, Fault::Form))
            } else if reserved {
                if p.fd.is_some_and(|fd| fd.exceptions) {
                    continue;
                }
                Some((wire.fdf + 2, Fault::Form))
            } else if frame.fd && iso(p) != iso(&self.ports[winner]) {
                Some((wire.delimiter + 3, Fault::Crc))
            } else {
                let own = if p.source {
                    Speed {
                        nominal: p.timing,
                        data: tx.data,
                    }
                } else {
                    speed(p)
                };
                own.mismatch(tx, &wire).map(|k| (k, Fault::Stuff))
            };
            if let Some((k, f)) = problem {
                if !p.silent && !p.passive && (fault.is_none() || k < first) {
                    first = k;
                    fault = Some(f);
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
                wire.delimiter + 2
            } else {
                first
            }
        });
        let passive_flag =
            fault == Some(Fault::Ack) && transmitters.iter().all(|&i| self.ports[i].passive);
        let mut e = Event {
            start,
            end: start,
            frame,
            error_after,
            passive_flag,
            transmitters,
            lost,
            receivers,
            retries,
            kind: Kind::Start,
            timing: tx.nominal,
            fd,
            reserved,
        };
        e.end += e.waveform().iter().map(|(length, _)| length).sum::<u64>();
        self.idle = e.end + 3 * tx.nominal.bit;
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
    /// The next frame that the firmware has sent and another node has acknowledged.
    fn take_sent(&mut self, controller: usize) -> Option<CanFrame>;
}

pub struct PortState {
    /// The clock that counts the bit timing, or the system clock.
    pub hz: Option<u64>,
    pub timing: Timing,
    pub fd: Option<Fd>,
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
                let clock = board.sys_clk_hz();
                let p = board.can().unwrap().port(n);
                let hz = p.hz.unwrap_or(clock).max(1);
                let scale = |t: u64| ((t as u128 * PS as u128).div_ceil(hz as u128)) as u64;
                let timing = |t: Timing| Timing {
                    bit: scale(t.bit),
                    sample: scale(t.sample),
                    sjw: scale(t.sjw),
                    delay: scale(t.delay),
                };
                self.bus.set_fd(
                    id,
                    p.fd.map(|fd| Fd {
                        data: timing(fd.data),
                        ..fd
                    }),
                );
                self.bus
                    .configure(id, timing(p.timing), p.silent, p.enabled, p.passive);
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
        let mut at = e.start;
        let mut last = true;
        for (length, v) in e.waveform() {
            if v != last {
                writeln!(out, "#{at}\n{}!", v as u8).unwrap();
                last = v;
            }
            at += length;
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
}
impl CanInput {
    pub fn validate(&self) -> Result<(), &'static str> {
        if let Command::Send(f) = &self.action {
            f.validate()?;
        }
        Ok(())
    }
    pub fn apply(&self, host: &mut dyn CanHost) -> Result<(), String> {
        let n = self.controller;
        match &self.action {
            Command::Ack(on) => host.acknowledge(n, *on)?,
            Command::Send(f) => host.send(n, f.clone())?,
        }
        Ok(())
    }
}
