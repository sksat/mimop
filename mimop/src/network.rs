//! Boards that run together, with wires between their pins.
//!
//! The board that is furthest behind runs one instruction at a time. What an instruction does
//! to a pad takes effect at its end, and another board sees it at the first instruction
//! boundary at or after that moment. The result does not depend on the order of the boards.
use crate::{
    Emulator, InputError, RunError, SessionBoard,
    board_io::PadDrive,
    components::component::ComponentSpec,
    emulator::{RecordError, button_action},
    record::{
        input::{Action, Level, PinRef},
        session::Session,
        time::Timeline,
    },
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

struct Member {
    id: String,
    board: Box<dyn SessionBoard>,
    session: Session<'static>,
    components: Vec<ComponentSpec>,
    timeline: Timeline,
    now: Time,
    pads: Vec<Pad>,
}
impl Member {
    fn step(&mut self) -> Result<(), RunError> {
        let before = self.board.current_tick();
        self.session
            .advance(self.board.as_mut(), before.0 + 1)
            .map_err(RecordError::Session)?;
        let tick = self.board.current_tick();
        if self.board.is_halted() {
            return Err(RunError::Halted {
                tick,
                reason: self.board.halt_reason().unwrap_or("halted").into(),
            });
        }
        if tick <= before {
            return Err(RunError::NoProgress(tick));
        }
        Ok(())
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

/// Boards and the wires between them.
#[derive(Default)]
pub struct Network {
    members: Vec<Member>,
    nets: Vec<Net>,
    /// Changes that have not reached the other boards, by time, board and pad.
    pending: BTreeMap<(Time, usize, usize), PadDrive>,
    conflicts: Vec<Conflict>,
    /// The end of the last run, which the boards may have overshot.
    end: Time,
}

/// The level of a wire, and whether outputs disagree. Low wins such a conflict, as it usually
/// does between two push-pull outputs.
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
        if self.index(&id).is_ok() {
            return Err(NetworkError::DuplicateBoard(id));
        }
        let Tick(tick) = board.current_tick();
        let timeline = Timeline::new(tick, board.sys_clk_hz());
        self.members.push(Member {
            id,
            now: timeline.time_at(tick),
            timeline,
            board,
            session,
            components,
            pads: vec![],
        });
        Ok(())
    }

    /// Connect pins, given as the name of the board and of its pin.
    pub fn connect(&mut self, pins: &[(&str, &str)]) -> Result<(), NetworkError> {
        if pins.len() < 2 {
            return Err(NetworkError::ShortWire);
        }
        let mut found: Vec<(usize, u8)> = vec![];
        for &(id, name) in pins {
            let index = self.index(id)?;
            let member = &self.members[index];
            let board = &member.board;
            let error = || (id.to_owned(), name.to_owned());
            let pin = board.pin_by_name(name).ok_or_else(|| {
                let (board, pin) = error();
                NetworkError::UnknownPin { board, pin }
            })?;
            if !board.input_capabilities().can_drive(pin) {
                let (board, pin) = error();
                return Err(NetworkError::UnsupportedPin { board, pin });
            }
            if found.contains(&(index, pin)) || member.pads.iter().any(|pad| pad.pin == pin) {
                let (board, pin) = error();
                return Err(NetworkError::PinInUse { board, pin });
            }
            found.push((index, pin));
        }
        let net = self.nets.len();
        let mut pads = vec![];
        for ((index, pin), &(_, name)) in found.into_iter().zip(pins) {
            let member = &mut self.members[index];
            let drive = member.board.pad_drive(pin);
            pads.push((index, member.pads.len()));
            member.pads.push(Pad {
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
        self.settle(net, now).map_err(|e| self.input_error(e))
    }
    fn input_error(&self, (index, source): (usize, InputError)) -> NetworkError {
        NetworkError::Input {
            board: self.members[index].id.clone(),
            source,
        }
    }

    fn index(&self, id: &str) -> Result<usize, NetworkError> {
        self.members
            .iter()
            .position(|m| m.id == id)
            .ok_or_else(|| NetworkError::UnknownBoard(id.to_owned()))
    }
    /// The names of the boards, in the order in which they were added.
    pub fn boards(&self) -> impl Iterator<Item = &str> {
        self.members.iter().map(|m| m.id.as_str())
    }
    /// A board, for reading its state.
    pub fn board(&self, id: &str) -> Result<&dyn SessionBoard, NetworkError> {
        Ok(self.members[self.index(id)?].board.as_ref())
    }
    pub fn components(&self, id: &str) -> Result<&[ComponentSpec], NetworkError> {
        Ok(&self.members[self.index(id)?].components)
    }
    pub fn take_uart_tx(&mut self, id: &str, port: u8) -> Result<Vec<u8>, NetworkError> {
        let index = self.index(id)?;
        Ok(self.members[index].session.take_uart_tx(port))
    }
    /// The time that every board has reached.
    pub fn time(&self) -> Duration {
        duration(self.now())
    }
    fn now(&self) -> Time {
        self.members.iter().map(|m| m.now).min().unwrap_or(0)
    }
    /// Take the conflicts found since the last call. Only the first 1000 are kept.
    pub fn take_conflicts(&mut self) -> Vec<Conflict> {
        std::mem::take(&mut self.conflicts)
    }

    /// Apply an input to one board. A level on a wired pin acts on the whole wire.
    pub fn input(&mut self, id: &str, action: Action) -> Result<(), NetworkError> {
        let index = self.index(id)?;
        self.apply(index, action)
            .map_err(|source| NetworkError::Input {
                board: id.to_owned(),
                source,
            })
    }
    pub fn set_button(&mut self, id: &str, name: &str, pressed: bool) -> Result<(), NetworkError> {
        let index = self.index(id)?;
        let member = &self.members[index];
        button_action(member.board.as_ref(), &member.components, name, pressed)
            .and_then(|action| self.apply(index, action))
            .map_err(|source| NetworkError::Input {
                board: id.to_owned(),
                source,
            })
    }
    fn apply(&mut self, index: usize, mut action: Action) -> Result<(), InputError> {
        let member = &mut self.members[index];
        if let Action::Gpio { pin, level } = &mut action {
            let number = match pin {
                PinRef::Number(n) => *n,
                PinRef::Name(name) => member
                    .board
                    .pin_by_name(name)
                    .ok_or_else(|| InputError::Unsupported(name.clone()))?,
            };
            *pin = PinRef::Number(number);
            if let Some(pad) = member.pads.iter_mut().find(|pad| pad.pin == number) {
                pad.host = match level {
                    Level::High => PadDrive::High,
                    Level::Low => PadDrive::Low,
                    Level::Release => PadDrive::Floating,
                };
                let (net, now) = (pad.net, self.now());
                return self.settle(net, now).map_err(|(_, source)| source);
            }
        }
        member.session.input(member.board.as_mut(), action)?;
        self.sample(index);
        Ok(())
    }

    /// Run every board for a time, counted from the end of the last run. Instructions are not
    /// split, so [`time`](Self::time) may be a little later. A board that halts stops the run.
    pub fn run_for(&mut self, duration: Duration) -> Result<(), NetworkError> {
        self.end += duration.as_nanos() * ATTO_PER_NS;
        while self.now() < self.end {
            self.step_boards()?;
        }
        Ok(())
    }

    /// Run one instruction on each board that is furthest behind. The next
    /// [`run_for`](Self::run_for) counts from there.
    pub fn step(&mut self) -> Result<(), NetworkError> {
        self.step_boards()?;
        self.end = self.end.max(self.now());
        Ok(())
    }
    fn step_boards(&mut self) -> Result<(), NetworkError> {
        let now = self.now();
        // No board can change a pad at or before `now` any more.
        while let Some(entry) = self.pending.first_entry()
            && entry.key().0 <= now
        {
            let at = entry.key().0;
            let mut nets = vec![];
            // Changes at one moment act together, whichever board comes first.
            while let Some(entry) = self.pending.first_entry()
                && entry.key().0 == at
            {
                let ((_, member, pad), drive) = entry.remove_entry();
                let pad = &mut self.members[member].pads[pad];
                pad.visible = drive;
                if !nets.contains(&pad.net) {
                    nets.push(pad.net);
                }
            }
            for net in nets {
                self.settle(net, at).map_err(|e| self.input_error(e))?;
            }
        }
        for index in 0..self.members.len() {
            let member = &mut self.members[index];
            if member.now != now {
                continue;
            }
            member.step().map_err(|source| NetworkError::Run {
                board: member.id.clone(),
                source: Box::new(source),
            })?;
            let board = &member.board;
            for &(tick, level, enabled) in board.gpio_step_edges() {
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
            let tick = board.current_tick().0;
            member.now = member.timeline.time_at(tick);
            member.timeline.note(tick, board.sys_clk_hz());
            self.sample(index);
        }
        Ok(())
    }

    /// Record what a board does to its wired pads at its current time.
    fn sample(&mut self, index: usize) {
        let member = &mut self.members[index];
        let board = &member.board;
        for (i, pad) in member.pads.iter_mut().enumerate() {
            let drive = board.pad_drive(pad.pin);
            if drive != pad.drive {
                pad.drive = drive;
                self.pending.insert((member.now, index, i), drive);
            }
        }
    }

    /// Bring the level of a wire to its pins.
    fn settle(&mut self, net: usize, at: Time) -> Result<(), (usize, InputError)> {
        let drives = |members: &[Member], except: Option<(usize, usize)>| {
            resolve(self.nets[net].pads.iter().flat_map(|&(member, pad)| {
                let p = &members[member].pads[pad];
                // A pad adds its own output to what the others do.
                let own = except == Some((member, pad));
                [if own { PadDrive::Floating } else { p.visible }, p.host]
            }))
        };
        let (_, conflict) = drives(&self.members, None);
        for i in 0..self.nets[net].pads.len() {
            let (index, pad) = self.nets[net].pads[i];
            let (others, _) = drives(&self.members, Some((index, pad)));
            let member = &mut self.members[index];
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
            member
                .board
                .drive_gpio(pad.pin, level)
                .map_err(|error| (index, error))?;
        }
        if conflict && !self.nets[net].conflict && self.conflicts.len() < MAX_CONFLICTS {
            let pins = self.nets[net]
                .pads
                .iter()
                .map(|&(member, pad)| {
                    let member = &self.members[member];
                    format!("{}.{}", member.id, member.pads[pad].label)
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

fn duration(time: Time) -> Duration {
    Duration::from_nanos(u64::try_from(time / ATTO_PER_NS).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests;
