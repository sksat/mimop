//! Two independent RP I2C buses, optionally joined through GPIO FUNCSEL=3.
use super::*;
use mimop::board_io::{I2cResult, I2cTransfer, InputError};
use mimop::components::i2c_bus::{
    Event::{self, *},
    External, I2cBus, Owner, Reply,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Network {
    lines: [Line; 2],
    #[serde(skip)]
    deadline: Option<u64>,
    #[serde(skip)]
    spi_due: Option<u64>,
    wire: Option<[u8; 4]>,
    results: VecDeque<I2cResult>,
    pub unsupported: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Line {
    bus: I2cBus,
    external: Option<External>,
    addressed: bool,
    reading: bool,
    abort: u32,
}
impl Network {
    pub fn defer(&mut self, n: u64) {
        for line in &mut self.lines {
            line.bus.defer(n);
        }
        for d in [&mut self.spi_due, &mut self.deadline]
            .into_iter()
            .flatten()
        {
            *d = d.saturating_add(n);
        }
    }
    pub fn wire(&mut self, pins: [u8; 4]) -> Result<(), InputError> {
        if pins
            .iter()
            .enumerate()
            .any(|(i, p)| *p >= 48 || *p % 4 != i as u8)
        {
            return Err(InputError::InvalidArgument(
                "I2C0 SDA/SCL and I2C1 SDA/SCL pins".into(),
            ));
        }
        self.wire = Some(pins);
        Ok(())
    }
    pub fn reset_controller(&mut self, index: usize, now: u64) {
        for (bus, line) in self.lines.iter_mut().enumerate() {
            match line.bus.owner() {
                Some(Owner::Controller(n)) if n as usize == index => {
                    line.bus.port.start();
                    line.bus.release();
                    line.addressed = false;
                    line.abort = 0;
                }
                Some(owner)
                    if line.addressed
                        && (owner != Owner::External || bus == index || self.wire.is_some()) =>
                {
                    line.bus.resume(now);
                    line.addressed = false;
                }
                _ => {}
            }
        }
        self.refresh();
    }
    pub fn wired(&self) -> bool {
        self.wire.is_some()
    }
    fn joined(&self, mask: u64) -> bool {
        self.wire
            .is_some_and(|pins| pins.iter().all(|p| mask & (1 << p) != 0))
    }
    pub fn port(&mut self, index: usize) -> &mut mimop::components::i2c_target::I2cPort {
        &mut self.lines[index].bus.port
    }
    pub fn due(&self) -> u64 {
        self.deadline.unwrap_or(u64::MAX)
    }
    // Share the existing RP serial event barrier, including the idle fast path.
    pub fn set_spi_due(&mut self, due: u64) {
        self.spi_due = (due != u64::MAX).then_some(due);
        self.refresh();
    }
    fn refresh(&mut self) {
        self.deadline = if self.unsupported.is_some() {
            Some(0)
        } else {
            self.lines
                .iter()
                .filter_map(|l| l.bus.next_event())
                .chain(self.spi_due)
                .min()
        };
    }
    pub fn input(&mut self, now: u64, hz: u32, x: I2cTransfer) -> Result<(), InputError> {
        x.validate()?;
        if x.address == 0 {
            return Err(InputError::Unsupported("I2C general call".into()));
        }
        let line = self
            .lines
            .get_mut(x.bus as usize)
            .ok_or_else(|| InputError::InvalidArgument("I2C bus".into()))?;
        line.bus
            .claim(Owner::External, hz, x.hz)
            .map_err(|e| InputError::Unsupported(e.into()))?;
        line.reading = x.write.is_empty() && x.read > 0;
        line.external = Some(External {
            output: I2cResult {
                bus: x.bus,
                ..Default::default()
            },
            request: x,
            written: 0,
        });
        line.bus.schedule(now, Start);
        self.refresh();
        Ok(())
    }
    pub fn result(&mut self) -> Option<I2cResult> {
        self.results.pop_front()
    }
    pub fn sync(&mut self, now: u64, mask: u64, a: &mut I2c, b: &mut I2c) {
        self.advance(now, mask, a, b);
        self.refresh();
    }
    fn advance(&mut self, now: u64, mask: u64, a: &mut I2c, b: &mut I2c) {
        let joined = self.joined(mask);
        let mut controllers = [a, b];
        for (i, c) in controllers.iter_mut().enumerate() {
            if !c.is_enabled() {
                continue;
            }
            if let Some(reason) = c.unsupported_mode() {
                self.unsupported = Some(reason.into());
                return;
            }
            let abort = c.enable & ENABLE_ABORT != 0;
            if c.is_master()
                && (abort || c.peek_cmd().is_some() && c.enable & ENABLE_TX_CMD_BLOCK == 0)
            {
                let line = &mut self.lines[i];
                if line.bus.owner() == Some(Owner::External) {
                    self.unsupported = Some("I2C multiple masters".into());
                    return;
                }
                if line.bus.owner().is_none()
                    && let Some(period) = c.byte_cycles()
                {
                    line.bus
                        .claim(Owner::Controller(i as u8), period / 9, 1)
                        .unwrap();
                    line.reading = matches!(c.peek_cmd(), Some(Cmd::Read(_)));
                    line.bus.schedule(now, if abort { Stop } else { Start });
                    c.activity = true;
                }
            }
        }
        if joined && self.lines.iter().all(|l| l.bus.owner().is_some()) {
            self.unsupported = Some("I2C multiple masters (arbitration unsupported)".into());
            return;
        }
        for i in 0..2 {
            let line = &mut self.lines[i];
            let Some(owner) = line.bus.owner() else {
                continue;
            };
            let [ref mut a, ref mut b] = controllers;
            let (local, peer) = if i == 0 {
                (&mut **a, &mut **b)
            } else {
                (&mut **b, &mut **a)
            };
            if line.addressed && !joined && owner != Owner::External {
                peer.activity = false;
                peer.raw_latched &= !INT_RD_REQ;
            }
            let (master, mut target) = if owner == Owner::External {
                let address = line.external.as_ref().unwrap().request.address;
                let peer_matches = joined && peer.accepts(address);
                if peer_matches && local.accepts(address) {
                    self.unsupported = Some("I2C duplicate target address".into());
                    return;
                }
                (None, Some(if peer_matches { peer } else { local }))
            } else {
                (Some(local), joined.then_some(peer))
            };
            if line.addressed && target.as_ref().is_none_or(|t| !t.is_enabled()) {
                line.addressed = false;
                line.bus.resume(now);
            }
            if let Some(t) = target.as_mut()
                && let Some(event) = line.bus.held()
                && !t.stretch(event, false)
            {
                line.bus.resume(now)
            }
            if let Some(m) = master.as_ref()
                && line.bus.next_event().is_none()
                && line.bus.held().is_none()
                && let Some(event) = line.command(m)
            {
                line.schedule(now, event, target.as_deref_mut())
            }
            let mut master = master;
            while let Some(at) = line.bus.next_event().filter(|at| *at <= now) {
                let event = line.bus.take_due(at).unwrap();
                // RP2040 §2.19.2. Sample routed pads at byte boundaries,
                // only when a bus event actually fires.
                if line.bus.port.has_routes() {
                    line.bus.port.refresh_links(|r| {
                        let pins = (1u64 << r.scl) | (1u64 << r.sda);
                        mask & pins == pins
                    });
                }
                let response = line.deliver(event, target.as_deref_mut());
                let next = if let Some(m) = master.as_deref_mut() {
                    line.controller(m, event, response)
                } else {
                    line.external
                        .as_mut()
                        .unwrap()
                        .advance(&mut line.reading, event, response)
                };
                if let Some(next) = next {
                    line.schedule(at, next, target.as_deref_mut());
                } else if event == Stop {
                    line.bus.release();
                    if let Some(ext) = line.external.take() {
                        self.results.push_back(ext.output)
                    }
                    break;
                }
            }
        }
    }
}

impl Line {
    fn deliver(&mut self, event: Event, target: Option<&mut I2c>) -> Reply {
        if let Some(t) = target
            && t.is_enabled()
            && !t.is_master()
            && t.con & CON_IC_SLAVE_DISABLE == 0
        {
            match event {
                Start | Restart => {
                    t.start(self.addressed);
                    self.addressed = false;
                }
                Address(addr, read) if t.slave_address() == addr as u32 => {
                    self.addressed = true;
                    t.address(read);
                    return Reply::Ack;
                }
                Stop => {
                    t.stop(self.addressed);
                    self.addressed = false;
                }
                _ if self.addressed => return t.exchange(event),
                _ => {}
            }
        }
        self.bus.exchange(event)
    }
    fn schedule(&mut self, now: u64, event: Event, target: Option<&mut I2c>) {
        if self.addressed && target.is_some_and(|t| t.stretch(event, true)) {
            self.bus.hold(event)
        } else {
            self.bus.schedule(now, event)
        }
    }
}

mod master;
mod wiring;
impl mimop::state::RestoreState for Network {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        for (i, l) in self.lines.iter().enumerate() {
            l.bus.validate_restored()?;
            if l.bus
                .port
                .routes()
                .iter()
                .filter_map(|l| l.route)
                .any(|r| r.scl >= 30 || r.sda >= 30)
            {
                return Err(mimop::state::StateError::InvalidState("RP I2C pins".into()));
            }
            if self.wire.is_some_and(|pins| {
                pins.iter()
                    .enumerate()
                    .any(|(i, p)| *p >= 48 || *p % 4 != i as u8)
            }) || (l.bus.owner() == Some(Owner::External)) != l.external.is_some()
                || (l.addressed && l.bus.owner().is_none())
                || (l.bus.held().is_some() && !l.addressed)
                || matches!(l.bus.owner(),Some(Owner::Controller(n)) if n as usize!=i)
                || l.external.as_ref().is_some_and(|e| {
                    e.request.bus as usize != i
                        || e.request.address == 0
                        || e.request.validate().is_err()
                        || e.written > e.request.write.len()
                        || e.output.bus != e.request.bus
                        || e.output.bytes.len() > e.request.read as usize
                        || e.output.acks.len() > e.request.write.len() + 2
                })
            {
                return Err(mimop::state::StateError::InvalidState(
                    "I2C participant".into(),
                ));
            }
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        self.refresh()
    }
}
