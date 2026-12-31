//! Two independent RP I2C buses, optionally joined through GPIO FUNCSEL=3.
use super::*;
use master::Master;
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
    addressed: u8,
    missed: u8,
    timeout: Option<u64>,
    high: u8,
    ten: u8,
    general: bool,
    masters: [Option<Master>; 2],
    host_event: Option<Event>,
    started: u64,
    reading: bool,
}
pub(super) const HOST_TIMEOUT: u64 = 5_000_000;

fn gated(stopped: [bool; 2]) -> u8 {
    u8::from(stopped[0]) | u8::from(stopped[1]) << 1
}

impl Network {
    pub fn running_due(&self, stopped: [bool; 2]) -> u64 {
        self.lines
            .iter()
            .filter(|line| !line.paused(stopped))
            .filter_map(Line::due)
            .min()
            .unwrap_or(u64::MAX)
    }
    pub fn defer_controllers(&mut self, stopped: [bool; 2], n: u64) {
        for line in &mut self.lines {
            if line.paused(stopped) {
                line.bus.defer(n);
            } else if line.bus.next_event().is_some() {
                line.missed |= gated(stopped);
            }
        }
        self.refresh();
    }
    pub fn defer(&mut self, n: u64) {
        for line in &mut self.lines {
            line.bus.defer(n);
            if let Some(due) = &mut line.timeout {
                *due = due.saturating_add(n);
            }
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
        for line in &mut self.lines {
            if line.masters[index].take().is_some()
                && line.masters.iter().all(Option::is_none)
                && line.external.is_none()
            {
                line.bus.port.start();
                line.bus.release();
                line.addressed = 0;
            }
            if line.addressed & (1 << index) != 0 && line.bus.held().is_some() {
                line.bus.resume(now);
                line.timeout = None;
            }
            line.addressed &= !(1 << index);
            line.high &= !(1 << index);
            line.ten &= !(1 << index);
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
                .filter_map(Line::due)
                .chain(self.spi_due)
                .min()
        };
    }
    pub fn input(&mut self, now: u64, hz: u32, x: I2cTransfer) -> Result<(), InputError> {
        x.validate()?;
        let line = self
            .lines
            .get_mut(x.bus as usize)
            .ok_or_else(|| InputError::InvalidArgument("I2C bus".into()))?;
        if line.bus.owner().is_none() {
            line.started = now;
            line.missed = 0;
            line.bus
                .claim(Owner::External, hz, x.hz)
                .map_err(|e| InputError::Unsupported(e.into()))?;
            line.bus.schedule(now, Start);
        } else if line.started != now || line.bus.phase() != Some(Start) || line.external.is_some()
        {
            return Err(InputError::Unsupported("I2C bus busy".into()));
        }
        let host = mimop::components::i2c_bus::HostMaster::new(x);
        line.reading = host.reading;
        line.host_event = Some(host.next);
        line.external = Some(host.transfer);
        self.refresh();
        Ok(())
    }
    pub fn result(&mut self) -> Option<I2cResult> {
        self.results.pop_front()
    }
    pub fn sync(&mut self, now: u64, mask: u64, a: &mut I2c, b: &mut I2c) {
        self.sync_clocked(now, mask, a, b, [false; 2]);
    }
    pub fn sync_clocked(
        &mut self,
        now: u64,
        mask: u64,
        a: &mut I2c,
        b: &mut I2c,
        stopped: [bool; 2],
    ) {
        self.advance(now, mask, a, b, stopped);
        self.refresh();
    }
    fn advance(&mut self, now: u64, mask: u64, a: &mut I2c, b: &mut I2c, stopped: [bool; 2]) {
        let joined = self.joined(mask);
        let mut chips = [a, b];
        if joined && self.lines.iter().all(|l| l.bus.owner().is_some()) {
            let [a, b] = &mut self.lines;
            let (host, controller) = if a.external.is_some() { (a, b) } else { (b, a) };
            if host.started != controller.started
                || host.external.is_none()
                || controller.external.is_some()
                || host.bus.phase() != Some(Start)
                || controller.bus.phase() != Some(Start)
            {
                self.unsupported = Some("I2C joining two busy buses".into());
                return;
            }
            host.masters = std::mem::take(&mut controller.masters);
            controller.bus.release();
        }
        self.start_masters(now, joined, &mut chips, stopped);
        let mut released = false;
        for i in 0..2 {
            let [a, b] = &mut self.lines;
            let (line, other) = if i == 0 { (a, b) } else { (b, a) };
            if line.bus.owner().is_none() || line.paused(stopped) {
                continue;
            }
            let connected = if joined { 3 } else { 1 << i };
            if !joined && line.masters[1 - i].is_some() {
                self.unsupported = Some("I2C disconnected during arbitration".into());
                return;
            }
            if let Err(e) = line.run(
                now,
                mask,
                (connected, gated(stopped)),
                &mut chips,
                &mut other.bus,
                &mut self.results,
            ) {
                self.unsupported = Some(e.into());
                return;
            }
            released |= line.bus.owner().is_none();
        }
        if released {
            self.start_masters(now, joined, &mut chips, stopped);
        }
    }
    fn start_masters(
        &mut self,
        now: u64,
        joined: bool,
        chips: &mut [&mut I2c; 2],
        stopped: [bool; 2],
    ) {
        for i in 0..2 {
            let c = &chips[i];
            if stopped[i] || !c.is_enabled() || !c.is_master() {
                continue;
            }
            let abort = c.enable & ENABLE_ABORT != 0;
            if !abort && (c.peek_cmd().is_none() || c.enable & ENABLE_TX_CMD_BLOCK != 0) {
                continue;
            }
            let Some(period) = c.byte_cycles() else {
                continue;
            };
            if self.lines.iter().any(|l| l.masters[i].is_some()) {
                continue;
            }
            let index = if joined && self.lines[1 - i].bus.owner().is_some() {
                1 - i
            } else {
                i
            };
            let line = &mut self.lines[index];
            if line.bus.owner().is_none() {
                line.bus
                    .claim(Owner::Controller(i as u8), period / 9, 1)
                    .unwrap();
                line.started = now;
                line.missed = 0;
                line.bus.schedule(now, if abort { Stop } else { Start });
            } else if line.started != now || line.bus.phase() != Some(Start) || abort {
                continue;
            }
            line.masters[i] = Some(Master {
                next: Some(if abort { Stop } else { Start }),
                reading: matches!(c.peek_cmd(), Some(Cmd::Read(_))),
                ..Default::default()
            });
            if line.external.is_none() && line.masters.iter().all(Option::is_some) {
                // Wired SCL stays low until both release it, then falls at the first low drive.
                let (h0, l0) = chips[0].scl_counts();
                let (h1, l1) = chips[1].scl_counts();
                line.set_period(h0.min(h1) + l0.max(l1));
                line.bus.schedule(now, Start);
            }
            chips[i].activity = true;
        }
    }
}

impl Line {
    fn due(&self) -> Option<u64> {
        self.bus.next_event().or(self.timeout)
    }
    fn paused(&self, stopped: [bool; 2]) -> bool {
        self.external.is_none()
            && self.masters.iter().any(Option::is_some)
            && self
                .masters
                .iter()
                .enumerate()
                .all(|(i, m)| m.is_none() || stopped[i])
    }

    fn set_period(&mut self, period: u32) {
        let owner = self.bus.owner().unwrap();
        self.bus.release();
        self.bus.claim(owner, period, 1).unwrap();
    }
    fn run(
        &mut self,
        now: u64,
        mask: u64,
        (connected, stopped): (u8, u8),
        chips: &mut [&mut I2c; 2],
        other: &mut I2cBus,
        results: &mut VecDeque<I2cResult>,
    ) -> Result<(), &'static str> {
        if self.timeout.is_some_and(|due| now >= due) {
            self.timeout = None;
            self.host_event = None;
            results.push_back(self.external.take().unwrap().output);
        }
        // The datasheets leave gated outputs unspecified. Hold their byte-boundary
        // levels so only a stretch already in progress keeps SCL low.
        let held = self.bus.held().is_some();
        for (i, c) in chips.iter_mut().enumerate() {
            let bit = 1 << i;
            if (stopped | self.missed) & bit != 0 {
                self.masters[i] = None;
            }
            if stopped & bit != 0 {
                if !held {
                    self.addressed &= !bit;
                }
                continue;
            }
            if self.addressed & (1 << i) != 0 && (connected & (1 << i) == 0 || !c.is_enabled()) {
                self.addressed &= !(1 << i);
                c.activity = false;
                c.raw_latched &= !INT_RD_REQ;
            }
            if !c.is_enabled() {
                self.masters[i] = None;
            }
        }
        if self.external.is_none() && self.masters.iter().all(Option::is_none) {
            self.bus.port.start();
            self.bus.release();
            self.addressed = 0;
            return Ok(());
        }
        if let Some(event) = self.bus.held()
            && !self.stretch(chips, event, false)
        {
            self.timeout = None;
            self.bus.resume(now)
        }
        if self.bus.phase().is_none() {
            self.schedule(now, chips, other, connected)?;
        }
        while let Some(at) = self.bus.next_event().filter(|at| *at <= now) {
            let mut event = self.bus.take_due(at).unwrap();
            // Keep the phase deadline but exclude drivers that lost their clock.
            if stopped != 0 || self.missed != 0 {
                let mut choice = self.host_event;
                for master in self.masters.iter().flatten() {
                    if let Some(next) = master.next {
                        choice = Some(Self::arbitrate(choice, next)?);
                    }
                }
                event = choice.unwrap_or(event);
            }
            let mut lost = false;
            // The first differing bit decides the byte. Equal drivers continue together.
            for (m, c) in self.masters.iter_mut().zip(chips.iter_mut()) {
                if m.as_ref().is_some_and(|d| d.next != Some(event)) {
                    c.tx_fifo.pop_front();
                    lost = true;
                    c.abort_fifo(ARB_LOST);
                    c.activity = false;
                    *m = None;
                }
            }
            if self.host_event.is_some_and(|e| e != event) {
                results.push_back(self.external.take().unwrap().output);
                self.host_event = None;
                lost = true;
            }
            if lost
                && self.external.is_none()
                && let Some(winner) = self.masters.iter().position(Option::is_some)
                && let Some(period) = chips[winner].byte_cycles()
            {
                self.set_period(period / 9);
            }
            if matches!(event, Start | Restart) {
                self.missed = stopped;
            } else {
                self.missed |= stopped;
            }
            self.addressed &= !self.missed;
            self.high &= !self.missed;
            self.ten &= !self.missed;
            let reply = self.deliver(event, mask, connected, chips, other);
            for (i, (m, c)) in self.masters.iter_mut().zip(chips.iter_mut()).enumerate() {
                if let Some(d) = m {
                    d.next = d.controller(c, event, reply);
                    if event == Stop && d.next.is_none() {
                        *m = None;
                    }
                } else if (connected & !stopped) & (1 << i) != 0 && c.is_enabled() && c.is_master()
                {
                    match event {
                        Start | Restart => c.raw_latched |= INT_START_DET | INT_ACTIVITY,
                        Stop => c.set_stop_det(),
                        _ => {}
                    }
                }
            }
            if let Some(host) = self.external.as_mut() {
                self.host_event = host.advance(&mut self.reading, event, reply);
                if self.host_event.is_none() {
                    results.push_back(self.external.take().unwrap().output);
                }
            }
            if event == Stop && self.external.is_none() && self.masters.iter().all(Option::is_none)
            {
                self.bus.release();
                break;
            }
            self.schedule(at, chips, other, connected)?;
        }
        Ok(())
    }
    fn stretch(&self, chips: &mut [&mut I2c; 2], event: Event, first: bool) -> bool {
        let mut hold = false;
        for (i, t) in chips.iter_mut().enumerate() {
            if self.addressed & (1 << i) != 0 {
                hold |= t.stretch(event, first)
            }
        }
        hold
    }
    fn arbitrate(choice: Option<Event>, next: Event) -> Result<Event, &'static str> {
        Ok(match (choice, next) {
            (None, _) => next,
            (Some(prev), _) if prev == next => prev,
            (Some(Address(a, r)), Address(b, s)) => {
                if (a, r) < (b, s) {
                    Address(a, r)
                } else {
                    next
                }
            }
            (Some(Write(a)), Write(b)) => Write(a.min(b)),
            (Some(Ack(_)), Ack(_)) => Ack(true),
            _ => return Err("I2C arbitration between STOP, RESTART and data"),
        })
    }
    fn wait_for_clock(&mut self, now: u64) {
        if self.external.is_some() {
            self.timeout.get_or_insert(now.saturating_add(HOST_TIMEOUT));
        }
    }
    fn schedule(
        &mut self,
        now: u64,
        chips: &mut [&mut I2c; 2],
        other: &mut I2cBus,
        connected: u8,
    ) -> Result<(), &'static str> {
        let mut choice = self.host_event;
        for (m, c) in self.masters.iter_mut().zip(chips.iter()) {
            let Some(d) = m else { continue };
            if d.next.is_none() {
                d.next = d.command(c)
            }
            let Some(next) = d.next else {
                self.wait_for_clock(now);
                return Ok(());
            };
            choice = Some(match choice {
                None => next,
                Some(prev) => prev.arbitrate(next)?,
            });
        }
        if let Some(event) = choice {
            if self.stretch(chips, event, true) {
                self.wait_for_clock(now);
                self.bus.hold(event)
            } else {
                self.timeout = None;
                let mut delay = 0;
                if matches!(event, Read | Write(_)) {
                    delay = self.bus.port.stretch_cycles();
                    if connected == 3 {
                        delay = delay.max(other.port.stretch_cycles())
                    }
                }
                self.bus.schedule(now.saturating_add(delay.into()), event)
            }
        }
        Ok(())
    }
    fn deliver(
        &mut self,
        event: Event,
        mask: u64,
        connected: u8,
        chips: &mut [&mut I2c; 2],
        other: &mut I2cBus,
    ) -> Reply {
        let mut ack = false;
        let mut byte = 255;
        for bus in [&mut self.bus, other]
            .into_iter()
            .take(if connected == 3 { 2 } else { 1 })
        {
            if bus.port.has_routes() {
                bus.port.refresh_links(|r| {
                    let pins = (1u64 << r.scl) | (1u64 << r.sda);
                    mask & pins == pins
                })
            }
            match bus.exchange(event) {
                Reply::Ack => ack = true,
                Reply::Byte(v) => byte = byte.min(v),
                Reply::Nack => {}
            }
        }
        let mut sent = [None; 2];
        for (i, t) in chips.iter_mut().enumerate() {
            let bit = 1 << i;
            if connected & !self.missed & bit == 0
                || !t.is_enabled()
                || t.is_master()
                || t.con & CON_IC_SLAVE_DISABLE != 0
            {
                continue;
            }
            let selected = self.addressed & bit != 0;
            let ten = t.con & CON_10BIT_SLAVE != 0;
            match event {
                Start | Restart => {
                    t.start(selected);
                    self.addressed &= !bit;
                    self.high &= !bit;
                    if event == Start {
                        self.ten &= !bit;
                    }
                }
                Address(addr, read) => {
                    let general = addr == 0 && !read && t.ack_general;
                    if ten && addr == 0x78 | (t.sar >> 8) as u8 && !read {
                        self.high |= bit;
                        self.ten &= !bit;
                        ack = true;
                    } else if general
                        || (if ten {
                            read && self.ten & bit != 0 && addr == 0x78 | (t.sar >> 8) as u8
                        } else {
                            addr != 0 && addr < 0x78 && addr == t.sar as u8 & 127
                        })
                    {
                        if general {
                            t.raw_latched |= INT_GEN_CALL
                        }
                        self.general = general;
                        self.addressed |= bit;
                        t.address(read);
                        ack = true;
                    }
                }
                Write(low) if self.high & bit != 0 => {
                    self.high &= !bit;
                    if t.sar as u8 == low {
                        self.ten |= bit;
                        self.addressed |= bit;
                        self.general = false;
                        t.address(false);
                        ack = true;
                    }
                }
                Stop => {
                    t.stop(selected && !self.general);
                    self.addressed &= !bit;
                }
                _ if selected => match t.exchange(event) {
                    Reply::Ack => ack = true,
                    Reply::Byte(v) => {
                        sent[i] = Some(v);
                        byte = byte.min(v);
                    }
                    Reply::Nack => {}
                },
                _ => {}
            }
        }
        if event == Read {
            for (i, t) in chips.iter_mut().enumerate() {
                if sent[i].is_some_and(|v| v != byte) {
                    t.abort_fifo(ARB_LOST | ABRT_SLV_ARBLOST);
                    self.addressed &= !(1 << i);
                    t.activity = false;
                }
            }
            Reply::Byte(byte)
        } else if ack {
            Reply::Ack
        } else {
            Reply::Nack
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
            }) || l.host_event.is_some() != l.external.is_some()
                || l.bus.owner().is_some()
                    != (l.external.is_some() || l.masters.iter().any(Option::is_some))
                || (l.addressed | l.high | l.ten | l.missed) > 3
                || l.timeout.is_some() != (l.bus.next_event().is_none() && l.external.is_some())
                || (l.addressed != 0 && l.bus.owner().is_none())
                || (l.bus.held().is_some() && l.addressed == 0)
                || matches!(l.bus.owner(),Some(Owner::Controller(n)) if n as usize!=i)
                || l.external.as_ref().is_some_and(|e| {
                    e.request.bus as usize != i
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
