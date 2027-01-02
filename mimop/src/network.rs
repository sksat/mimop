//! Boards that run together, with wires between their pins.
//!
//! What an instruction does to a pad takes effect at its end, and another board sees it at the
//! first instruction boundary at or after that moment. The result does not depend on the order
//! of the boards. The wires are known up to the board that is furthest behind. A board that can
//! [run ahead](crate::board_io::BoardInput::run_ahead) goes on from there until it needs a newer
//! level, the others run one instruction at a time. Boards without wires run further, as nothing
//! reaches them before the [latency](Delay::latency) of the cable.
use crate::{
    Emulator, InputError, RunError, SessionBoard,
    board_io::PadDrive,
    components::component::ComponentSpec,
    emulator::{RecordError, button_action},
    record::{
        input::{Action, Level, PinRef},
        session::{CableFrame, FrameSource, Session},
        time::Timeline,
    },
    scenario::rng::Rng,
    time::Tick,
};
use std::{collections::BTreeMap, time::Duration};
use thiserror::Error;

/// Attoseconds since the boards were powered.
type Time = u128;
const ATTO_PER_NS: Time = 1_000_000_000;
const MAX_CONFLICTS: usize = 1000;

#[derive(Debug, Error)]
pub enum NetworkError {
    #[error("no board named {0:?}")]
    UnknownBoard(String),
    #[error("more than one board named {0:?}")]
    DuplicateBoard(String),
    #[error("{board}: no pin named {pin:?}")]
    UnknownPin { board: String, pin: String },
    #[error("{board}.{pin} cannot be wired")]
    UnsupportedPin { board: String, pin: String },
    #[error("{board}.{pin} is already wired")]
    PinInUse { board: String, pin: String },
    #[error("a wire needs at least two pins")]
    ShortWire,
    #[error("a cable needs at least two boards")]
    ShortCable,
    #[error("the latency of a cable is 1 ns to 1 h, and its jitter up to 1 h")]
    Delay,
    #[error("{0} has no Ethernet connector")]
    NoEthernet(String),
    #[error("the Ethernet connector of {0} is already in use")]
    EthernetInUse(String),
    #[error("{board}: {source}")]
    Input {
        board: String,
        #[source]
        source: InputError,
    },
    #[error("{board}: {source}")]
    Run {
        board: String,
        #[source]
        source: Box<RunError>,
    },
}

/// Two outputs drove a wire to different levels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub at: Duration,
    /// The pins on the wire, as `board.pin`.
    pub pins: Vec<String>,
}

/// The time that an Ethernet switch takes to forward a frame, between its last bit on the cable
/// of the sender and its first bit on the cable of a receiver that has no other frame waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delay {
    /// The shortest time. Zero would leave the boards no time to run without each other.
    pub latency: Duration,
    /// Each frame takes up to this much longer. Frames of one sender stay in order.
    pub jitter: Duration,
    /// Seed of the jitter.
    pub seed: u64,
}
impl Default for Delay {
    fn default() -> Self {
        Self {
            latency: Duration::from_micros(10),
            jitter: Duration::ZERO,
            seed: 0,
        }
    }
}
impl Delay {
    pub fn is_valid(&self) -> bool {
        let limit = Duration::from_secs(3600);
        !self.latency.is_zero() && self.latency <= limit && self.jitter <= limit
    }
}
struct Lan {
    boards: Vec<usize>,
    delay: Delay,
}
/// An Ethernet connector.
struct Port {
    /// Index of its LAN.
    lan: usize,
    times: Rng,
    sent: u64,
    /// When its last frame arrives.
    last: Time,
}
impl Port {
    fn delay(&mut self, delay: &Delay) -> Time {
        let jitter = self.times.int(0, delay.jitter.as_nanos() as i64);
        attoseconds(delay.latency) + jitter.unwrap_or(0) as Time * ATTO_PER_NS
    }
}

/// A board of [`Links`], and the way to run it.
pub trait Node {
    fn board(&self) -> &dyn SessionBoard;
    fn board_mut(&mut self) -> &mut dyn SessionBoard;
    /// Run until `limit`, or until the clock changes.
    fn run(&mut self, limit: u64) -> Result<(), String> {
        self.board_mut().run_until_clock_change(Tick(limit));
        Ok(())
    }
    /// Whether [`run`](Self::run) may run several instructions.
    fn runs_segments(&self) -> bool {
        true
    }
}
impl<N: Node + ?Sized> Node for &mut N {
    fn board(&self) -> &dyn SessionBoard {
        (**self).board()
    }
    fn board_mut(&mut self) -> &mut dyn SessionBoard {
        (**self).board_mut()
    }
    fn run(&mut self, limit: u64) -> Result<(), String> {
        (**self).run(limit)
    }
    fn runs_segments(&self) -> bool {
        (**self).runs_segments()
    }
}
struct Member {
    board: Box<dyn SessionBoard>,
    session: Session<'static>,
    components: Vec<ComponentSpec>,
}
impl Node for Member {
    fn board(&self) -> &dyn SessionBoard {
        self.board.as_ref()
    }
    fn board_mut(&mut self) -> &mut dyn SessionBoard {
        self.board.as_mut()
    }
    fn run(&mut self, limit: u64) -> Result<(), String> {
        self.session.advance_segment(self.board.as_mut(), limit)
    }
    fn runs_segments(&self) -> bool {
        self.session.runs_segments()
    }
}
/// The side of a board that faces the others.
struct End {
    id: String,
    timeline: Timeline,
    now: Time,
    pads: Vec<Pad>,
    port: Option<Port>,
    /// Frames on their way to this board, by time, sender and order.
    inbox: BTreeMap<(Time, usize, u64), Vec<u8>>,
    /// The frames on the cable, if someone looks at them.
    frames: Option<Vec<CableFrame>>,
}
impl End {
    /// Whether the board may pass `known`, the time before which its wires are known.
    fn run_ahead(&self, node: &mut impl Node, known: Time) -> bool {
        let pins = self.pads.iter().filter(|pad| pad.pin < 64);
        let pins = pins.fold(0, |pins, pad| pins | 1 << pad.pin);
        let known = Tick(self.timeline.due_tick(known));
        node.runs_segments() && node.board_mut().run_ahead(pins, known)
    }
    /// Run until `until`, or one instruction if that is not in the future. A change of the
    /// clock ends the run early, so that its ticks can be told in time. So does a level that a
    /// board which runs ahead has to wait for.
    fn run(&self, node: &mut impl Node, until: Time, ahead: bool) -> Result<(), RunError> {
        let before = node.board().current_tick();
        let limit = self.timeline.due_tick(until).max(before.0 + 1);
        node.run(limit).map_err(RecordError::Session)?;
        let board = node.board();
        let tick = board.current_tick();
        if board.is_halted() {
            return Err(RunError::Halted {
                tick,
                reason: board.halt_reason().unwrap_or("halted").into(),
            });
        }
        if tick <= before && !ahead {
            return Err(RunError::NoProgress(tick));
        }
        Ok(())
    }
    /// Hand over the frames that have arrived. One for an unplugged or silent board is lost.
    fn receive_frames(&mut self, board: &mut dyn SessionBoard) {
        while let Some(entry) = self.inbox.first_entry()
            && entry.key().0 <= self.now
        {
            let ((at, ..), data) = entry.remove_entry();
            if let Some(port) = board.ethernet() {
                if let Some(frames) = &mut self.frames {
                    frames.push(cable_frame(at, FrameSource::Host, data.clone()));
                }
                let _ = port.push_frame(data);
                port.take_lost_frames();
            }
        }
    }
}
struct Pad {
    pin: u8,
    label: String,
    net: usize,
    /// As of the last instruction.
    drive: PadDrive,
    /// As the other boards know it at the current time of the network.
    visible: PadDrive,
    host: PadDrive,
    /// What the other ends of the wire do to this pad.
    input: Option<bool>,
}
#[derive(Default)]
struct Net {
    /// (board, index of the pad on that board)
    pads: Vec<(usize, usize)>,
    conflict: bool,
}

/// The wires and cables between boards that someone else holds. Every call takes the same boards,
/// in the order in which [`add`](Self::add) got them.
#[derive(Default)]
pub struct Links {
    ends: Vec<End>,
    nets: Vec<Net>,
    /// Changes that have not reached the other boards, by time, board and pad.
    pending: BTreeMap<(Time, usize, usize), PadDrive>,
    lans: Vec<Lan>,
    conflicts: Vec<Conflict>,
    /// The end of the last run, which the boards may have overshot.
    end: Time,
    in_step: bool,
}

/// What the drives add up to, and whether outputs disagree. Low wins such a conflict, as it
/// usually does between two push-pull outputs.
fn resolve(drives: impl Iterator<Item = PadDrive>) -> (PadDrive, bool) {
    let (mut low, mut high, mut up, mut down) = (false, false, false, false);
    for drive in drives {
        match drive {
            PadDrive::Low => low = true,
            PadDrive::High => high = true,
            PadDrive::PullUp => up = true,
            PadDrive::PullDown => down = true,
            PadDrive::Floating => {}
        }
    }
    let level = if low || high {
        PadDrive::output(!low)
    } else if up != down {
        [PadDrive::PullDown, PadDrive::PullUp][usize::from(up)]
    } else {
        PadDrive::Floating
    };
    (level, low && high)
}

impl Links {
    pub fn new() -> Self {
        Self::default()
    }
    /// Add a board. Its time counts from here on.
    pub fn add(
        &mut self,
        id: impl Into<String>,
        board: &dyn SessionBoard,
    ) -> Result<(), NetworkError> {
        let id = id.into();
        if self.index(&id).is_ok() {
            return Err(NetworkError::DuplicateBoard(id));
        }
        let Tick(tick) = board.current_tick();
        let timeline = Timeline::new(tick, board.sys_clk_hz());
        self.ends.push(End {
            id,
            now: timeline.time_at(tick),
            timeline,
            pads: vec![],
            port: None,
            inbox: BTreeMap::new(),
            frames: None,
        });
        Ok(())
    }

    /// Run one instruction at a time on every wired board, the reference for
    /// [running ahead](crate::board_io::BoardInput::run_ahead).
    #[doc(hidden)]
    pub fn run_in_step(&mut self) {
        self.in_step = true;
    }

    /// Connect pins, given as the name of the board and of its pin.
    pub fn connect(
        &mut self,
        nodes: &mut [impl Node],
        pins: &[(&str, &str)],
    ) -> Result<(), NetworkError> {
        if pins.len() < 2 {
            return Err(NetworkError::ShortWire);
        }
        let mut found: Vec<(usize, u8)> = vec![];
        for &(id, name) in pins {
            let index = self.index(id)?;
            let board = nodes[index].board();
            let error = || (id.to_owned(), name.to_owned());
            let pin = board.pin_by_name(name).ok_or_else(|| {
                let (board, pin) = error();
                NetworkError::UnknownPin { board, pin }
            })?;
            if !board.input_capabilities().can_drive(pin) {
                let (board, pin) = error();
                return Err(NetworkError::UnsupportedPin { board, pin });
            }
            if found.contains(&(index, pin)) || self.pad(index, pin).is_some() {
                let (board, pin) = error();
                return Err(NetworkError::PinInUse { board, pin });
            }
            found.push((index, pin));
        }
        let net = self.nets.len();
        let mut pads = vec![];
        for ((index, pin), &(_, name)) in found.into_iter().zip(pins) {
            let drive = nodes[index].board().pad_drive(pin);
            let end = &mut self.ends[index];
            pads.push((index, end.pads.len()));
            end.pads.push(Pad {
                pin,
                label: name.to_owned(),
                net,
                drive,
                visible: drive,
                host: PadDrive::Floating,
                input: None,
            });
        }
        self.nets.push(Net {
            pads,
            conflict: false,
        });
        let now = self.now();
        self.settle(nodes, net, now)
            .map_err(|e| self.input_error(e))
    }
    /// Connect the Ethernet connectors of boards through a switch. A frame reaches the other
    /// boards once it has been sent completely and forwarded.
    pub fn connect_ethernet(
        &mut self,
        nodes: &mut [impl Node],
        boards: &[&str],
        delay: Delay,
    ) -> Result<(), NetworkError> {
        if !delay.is_valid() {
            return Err(NetworkError::Delay);
        }
        if boards.len() < 2 {
            return Err(NetworkError::ShortCable);
        }
        let mut lan = vec![];
        for &id in boards {
            let index = self.index(id)?;
            if nodes[index].board_mut().ethernet().is_none() {
                return Err(NetworkError::NoEthernet(id.to_owned()));
            }
            if self.ends[index].port.is_some() || lan.contains(&index) {
                return Err(NetworkError::EthernetInUse(id.to_owned()));
            }
            lan.push(index);
        }
        for &index in &lan {
            let end = &mut self.ends[index];
            end.port = Some(Port {
                lan: self.lans.len(),
                times: Rng::new(delay.seed, &end.id),
                sent: 0,
                last: 0,
            });
            if let Some(port) = nodes[index].board_mut().ethernet() {
                // What it sent before had nowhere to go.
                port.take_frames();
                port.set_cable(true);
            }
        }
        self.lans.push(Lan { boards: lan, delay });
        Ok(())
    }
    fn input_error(&self, (index, source): (usize, InputError)) -> NetworkError {
        NetworkError::Input {
            board: self.ends[index].id.clone(),
            source,
        }
    }

    /// The place of a board among those that were added.
    pub fn index(&self, id: &str) -> Result<usize, NetworkError> {
        self.ends
            .iter()
            .position(|end| end.id == id)
            .ok_or_else(|| NetworkError::UnknownBoard(id.to_owned()))
    }
    /// The time that every board has reached.
    pub fn time(&self) -> Duration {
        duration(self.now())
    }
    fn now(&self) -> Time {
        self.ends.iter().map(|end| end.now).min().unwrap_or(0)
    }
    /// Take the conflicts found since the last call. Only the first 1000 are kept.
    pub fn take_conflicts(&mut self) -> Vec<Conflict> {
        std::mem::take(&mut self.conflicts)
    }

    /// Drive a pin from outside. On a wired pin this acts on the whole wire. Returns false if
    /// the pin has no wire, and does nothing then.
    pub fn drive(
        &mut self,
        nodes: &mut [impl Node],
        index: usize,
        pin: u8,
        level: Level,
    ) -> Result<bool, InputError> {
        let Some(pad) = self.ends[index].pads.iter_mut().find(|p| p.pin == pin) else {
            return Ok(false);
        };
        pad.host = match level {
            Level::High => PadDrive::High,
            Level::Low => PadDrive::Low,
            Level::Release => PadDrive::Floating,
        };
        let (net, now) = (pad.net, self.now());
        self.settle(nodes, net, now).map_err(|(_, source)| source)?;
        Ok(true)
    }
    fn pad(&self, index: usize, pin: u8) -> Option<&Pad> {
        self.ends[index].pads.iter().find(|pad| pad.pin == pin)
    }
    /// Keep the frames that a board sends and receives, for [`take_frames`](Self::take_frames).
    pub fn observe_frames(&mut self, index: usize) {
        self.ends[index].frames.get_or_insert_default();
    }
    /// Take the frames on the cable of a board since the last call.
    pub fn take_frames(&mut self, index: usize) -> Vec<CableFrame> {
        let frames = self.ends[index].frames.as_mut();
        frames.map(std::mem::take).unwrap_or_default()
    }

    /// Run every board for a time, counted from the end of the last run. Instructions are not
    /// split, so [`time`](Self::time) may be a little later. A board that halts stops the run.
    pub fn run_for(
        &mut self,
        nodes: &mut [impl Node],
        duration: Duration,
    ) -> Result<(), NetworkError> {
        self.sample_all(nodes);
        self.end += attoseconds(duration);
        while self.now() < self.end {
            self.advance(nodes, Some(self.end))?;
        }
        self.deliver(nodes)?;
        Ok(())
    }

    /// Run one instruction on each board that is furthest behind. The next
    /// [`run_for`](Self::run_for) counts from there.
    pub fn step(&mut self, nodes: &mut [impl Node]) -> Result<(), NetworkError> {
        self.sample_all(nodes);
        self.advance(nodes, None)?;
        self.deliver(nodes)?;
        self.end = self.end.max(self.now());
        Ok(())
    }
    /// The latest time of a board's peers at which nothing they send can reach it yet.
    fn lan_horizon(&self, index: usize) -> Time {
        let Some(port) = &self.ends[index].port else {
            return Time::MAX;
        };
        let lan = &self.lans[port.lan];
        let peers = lan.boards.iter().filter(|&&peer| peer != index);
        let first = peers.map(|&peer| self.ends[peer].now).min();
        first.map_or(Time::MAX, |now| now + attoseconds(lan.delay.latency))
    }
    /// The time before which every change on the wires of a board has reached it.
    fn known_until(&self, index: usize) -> Time {
        let wired = self.ends.iter().enumerate();
        let others = wired.filter(|(i, end)| *i != index && !end.pads.is_empty());
        // A change comes at the end of an instruction, so after the time that its board shows.
        let now = others.map(|(_, end)| end.now).min();
        let now = now.map_or(Time::MAX, |now| now + 1);
        let next = self.pending.first_key_value();
        next.map_or(now, |(&(at, ..), _)| now.min(at))
    }
    /// Bring to the other boards every change up to the time that all wired boards have reached.
    /// Returns that time.
    fn deliver(&mut self, nodes: &mut [impl Node]) -> Result<Time, NetworkError> {
        let wired = self.ends.iter().filter(|end| !end.pads.is_empty());
        let wired = wired.map(|end| end.now).min().unwrap_or(Time::MAX);
        // No board can change a pad at or before `wired` any more.
        while let Some(entry) = self.pending.first_entry()
            && entry.key().0 <= wired
        {
            let at = entry.key().0;
            let mut nets = vec![];
            // Changes at one moment act together, whichever board comes first.
            while let Some(entry) = self.pending.first_entry()
                && entry.key().0 == at
            {
                let ((_, index, pad), drive) = entry.remove_entry();
                let pad = &mut self.ends[index].pads[pad];
                pad.visible = drive;
                if !nets.contains(&pad.net) {
                    nets.push(pad.net);
                }
            }
            for net in nets {
                self.settle(nodes, net, at)
                    .map_err(|e| self.input_error(e))?;
            }
        }
        Ok(wired)
    }
    /// Run each board as far as the others allow, up to `end`, or one instruction on those that
    /// are furthest behind.
    fn advance(&mut self, nodes: &mut [impl Node], end: Option<Time>) -> Result<(), NetworkError> {
        let now = self.now();
        let wired = self.deliver(nodes)?;
        for (index, node) in nodes.iter_mut().enumerate() {
            let horizon = self.lan_horizon(index);
            let known = self.known_until(index);
            let member = &mut self.ends[index];
            let runs = match end {
                None => member.now == now,
                Some(end) => member.now < end.min(horizon),
            };
            if !runs {
                continue;
            }
            let wired_board = !member.pads.is_empty();
            let ahead = wired_board && !self.in_step && member.run_ahead(node, known);
            let until = match end {
                Some(end) if ahead || !wired_board => end.min(horizon),
                None => now,
                _ if member.now == wired => wired,
                _ => continue,
            };
            member.receive_frames(node.board_mut());
            let arrival = member.inbox.keys().next().map_or(Time::MAX, |key| key.0);
            if let Err(source) = member.run(node, until.min(arrival), ahead) {
                member.now = member.timeline.time_at(node.board().current_tick().0);
                return Err(NetworkError::Run {
                    board: member.id.clone(),
                    source: Box::new(source),
                });
            }
            for &(tick, level, enabled) in node.board().gpio_step_edges() {
                let at = member.timeline.time_at(tick);
                for (i, pad) in member.pads.iter_mut().enumerate() {
                    let bit = 1u64.checked_shl(pad.pin.into()).unwrap_or(0);
                    let drive = match (enabled & bit != 0, level & bit != 0) {
                        (true, high) => PadDrive::output(high),
                        // The edge does not tell the pull resistor; the end of the step does.
                        (false, _) if pad.drive.is_output() => PadDrive::Floating,
                        (false, _) => continue,
                    };
                    if drive != pad.drive {
                        pad.drive = drive;
                        self.pending.insert((at, index, i), drive);
                    }
                }
            }
            let mut frames = vec![];
            if let Some(port) = &mut member.port
                && let Some(host) = node.board_mut().ethernet()
            {
                let delay = &self.lans[port.lan].delay;
                for frame in host.take_frames() {
                    let sent = member.timeline.time_at(frame.end.0);
                    if let Some(frames) = &mut member.frames {
                        let data = frame.data.clone();
                        frames.push(cable_frame(sent, FrameSource::Firmware, data));
                    }
                    let at = sent + port.delay(delay);
                    port.last = port.last.max(at);
                    frames.push(((port.last, index, port.sent), frame.data));
                    port.sent += 1;
                }
            }
            let board = node.board();
            let tick = board.current_tick().0;
            member.now = member.timeline.time_at(tick);
            member.timeline.note(tick, board.sys_clk_hz());
            if let Some(port) = member.port.as_ref().filter(|_| !frames.is_empty()) {
                let lan = &self.lans[port.lan];
                for &peer in lan.boards.iter().filter(|&&peer| peer != index) {
                    self.ends[peer].inbox.extend(frames.iter().cloned());
                }
            }
            self.sample(index, node.board());
        }
        Ok(())
    }

    /// Record what a board does to its wired pads at its current time.
    fn sample(&mut self, index: usize, board: &dyn SessionBoard) {
        let member = &mut self.ends[index];
        for (i, pad) in member.pads.iter_mut().enumerate() {
            let drive = board.pad_drive(pad.pin);
            if drive != pad.drive {
                pad.drive = drive;
                self.pending.insert((member.now, index, i), drive);
            }
        }
    }

    /// Something else than a run, such as a reset, may have changed the boards.
    fn sample_all(&mut self, nodes: &[impl Node]) {
        for (index, node) in nodes.iter().enumerate() {
            self.sample(index, node.board());
        }
    }

    /// Bring the level of a wire to its pins.
    fn settle(
        &mut self,
        nodes: &mut [impl Node],
        net: usize,
        at: Time,
    ) -> Result<(), (usize, InputError)> {
        let drives = |ends: &[End], except: Option<(usize, usize)>| {
            resolve(self.nets[net].pads.iter().flat_map(|&(index, pad)| {
                let p = &ends[index].pads[pad];
                // A pad adds its own output to what the others do.
                let own = except == Some((index, pad));
                [if own { PadDrive::Floating } else { p.visible }, p.host]
            }))
        };
        let (_, conflict) = drives(&self.ends, None);
        for i in 0..self.nets[net].pads.len() {
            let (index, pad) = self.nets[net].pads[i];
            let (others, _) = drives(&self.ends, Some((index, pad)));
            let member = &mut self.ends[index];
            let pad = &mut member.pads[pad];
            let level = match (others, pad.visible) {
                (PadDrive::High, _) => Some(true),
                (PadDrive::Low, _) => Some(false),
                // Opposite pull resistors leave the pad with what it reads on its own.
                (PadDrive::PullUp, PadDrive::PullDown) | (PadDrive::PullDown, PadDrive::PullUp) => {
                    None
                }
                (PadDrive::PullUp, _) => Some(true),
                (PadDrive::PullDown, _) => Some(false),
                (PadDrive::Floating, _) => None,
            };
            if pad.input == level {
                continue;
            }
            pad.input = level;
            let at = Tick(member.timeline.due_tick(at));
            nodes[index]
                .board_mut()
                .drive_gpio_at(pad.pin, level, at)
                .map_err(|error| (index, error))?;
        }
        if conflict && !self.nets[net].conflict && self.conflicts.len() < MAX_CONFLICTS {
            let pins = self.nets[net]
                .pads
                .iter()
                .map(|&(index, pad)| {
                    let end = &self.ends[index];
                    format!("{}.{}", end.id, end.pads[pad].label)
                })
                .collect();
            self.conflicts.push(Conflict {
                at: duration(at),
                pins,
            });
        }
        self.nets[net].conflict = conflict;
        Ok(())
    }
}

/// Boards and the wires between them.
#[derive(Default)]
pub struct Network {
    members: Vec<Member>,
    links: Links,
}

impl Network {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a board with its firmware and components. Its time counts from here on.
    pub fn add(
        &mut self,
        id: impl Into<String>,
        emulator: Emulator<dyn SessionBoard>,
    ) -> Result<(), NetworkError> {
        let (board, session, components) = emulator.into_parts();
        self.add_member(id.into(), board, session, components)
    }
    /// Add a board that is ready to run. `components` are those already attached to it.
    pub fn add_board(
        &mut self,
        id: impl Into<String>,
        board: Box<dyn SessionBoard>,
        components: Vec<ComponentSpec>,
    ) -> Result<(), NetworkError> {
        let session = Session::new(Default::default());
        self.add_member(id.into(), board, session, components)
    }
    fn add_member(
        &mut self,
        id: String,
        board: Box<dyn SessionBoard>,
        session: Session<'static>,
        components: Vec<ComponentSpec>,
    ) -> Result<(), NetworkError> {
        self.links.add(id, board.as_ref())?;
        self.members.push(Member {
            board,
            session,
            components,
        });
        Ok(())
    }

    /// Run one instruction at a time on every wired board, the reference for
    /// [running ahead](crate::board_io::BoardInput::run_ahead).
    #[doc(hidden)]
    pub fn run_in_step(&mut self) {
        self.links.run_in_step();
    }

    /// Connect pins, given as the name of the board and of its pin.
    pub fn connect(&mut self, pins: &[(&str, &str)]) -> Result<(), NetworkError> {
        self.links.connect(&mut self.members, pins)
    }
    /// Connect the Ethernet connectors of boards through a switch. A frame reaches the other
    /// boards once it has been sent completely and forwarded.
    pub fn connect_ethernet(&mut self, boards: &[&str], delay: Delay) -> Result<(), NetworkError> {
        self.links
            .connect_ethernet(&mut self.members, boards, delay)
    }

    /// The names of the boards, in the order in which they were added.
    pub fn boards(&self) -> impl Iterator<Item = &str> {
        self.links.ends.iter().map(|end| end.id.as_str())
    }
    /// A board, for reading its state.
    pub fn board(&self, id: &str) -> Result<&dyn SessionBoard, NetworkError> {
        Ok(self.members[self.links.index(id)?].board())
    }
    pub fn components(&self, id: &str) -> Result<&[ComponentSpec], NetworkError> {
        Ok(&self.members[self.links.index(id)?].components)
    }
    pub fn take_uart_tx(&mut self, id: &str, port: u8) -> Result<Vec<u8>, NetworkError> {
        let index = self.links.index(id)?;
        Ok(self.members[index].session.take_uart_tx(port))
    }
    /// The time that every board has reached.
    pub fn time(&self) -> Duration {
        self.links.time()
    }
    /// Take the conflicts found since the last call. Only the first 1000 are kept.
    pub fn take_conflicts(&mut self) -> Vec<Conflict> {
        self.links.take_conflicts()
    }

    /// Apply an input to one board. A level on a wired pin acts on the whole wire.
    pub fn input(&mut self, id: &str, action: Action) -> Result<(), NetworkError> {
        let index = self.links.index(id)?;
        self.apply(index, action)
            .map_err(|source| self.links.input_error((index, source)))
    }
    pub fn set_button(&mut self, id: &str, name: &str, pressed: bool) -> Result<(), NetworkError> {
        let index = self.links.index(id)?;
        let member = &self.members[index];
        button_action(member.board.as_ref(), &member.components, name, pressed)
            .and_then(|action| self.apply(index, action))
            .map_err(|source| self.links.input_error((index, source)))
    }
    fn apply(&mut self, index: usize, mut action: Action) -> Result<(), InputError> {
        if let Action::Gpio { pin, level } = &mut action {
            let number = match pin {
                PinRef::Number(n) => *n,
                PinRef::Name(name) => self.members[index]
                    .board
                    .pin_by_name(name)
                    .ok_or_else(|| InputError::Unsupported(name.clone()))?,
            };
            *pin = PinRef::Number(number);
            let members = &mut self.members;
            if self.links.drive(members, index, number, *level)? {
                return Ok(());
            }
        }
        let member = &mut self.members[index];
        member.session.input(member.board.as_mut(), action)?;
        self.links.sample(index, member.board.as_ref());
        Ok(())
    }

    /// Run every board for a time, counted from the end of the last run. Instructions are not
    /// split, so [`time`](Self::time) may be a little later. A board that halts stops the run.
    pub fn run_for(&mut self, duration: Duration) -> Result<(), NetworkError> {
        self.links.run_for(&mut self.members, duration)
    }

    /// Run one instruction on each board that is furthest behind. The next
    /// [`run_for`](Self::run_for) counts from there.
    pub fn step(&mut self) -> Result<(), NetworkError> {
        self.links.step(&mut self.members)
    }
}

fn cable_frame(at: Time, source: FrameSource, data: Vec<u8>) -> CableFrame {
    let ns = u64::try_from(at / ATTO_PER_NS).unwrap_or(u64::MAX);
    CableFrame { ns, source, data }
}

fn attoseconds(time: Duration) -> Time {
    time.as_nanos() * ATTO_PER_NS
}

fn duration(time: Time) -> Duration {
    Duration::from_nanos(u64::try_from(time / ATTO_PER_NS).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests;
