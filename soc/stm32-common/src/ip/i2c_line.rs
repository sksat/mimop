//! Shared byte boundaries for firmware and scenario masters.
use super::i2c::I2cBus;
use mimop::components::i2c_target::I2cPort;
use mimop::{
    board_io::{I2cResult, I2cTransfer, InputError},
    bus_component::BusSignal,
    components::i2c_bus::{
        Event::{self, *},
        External, I2cBus as Clock, Owner, Reply,
    },
    state::{RestoreState, StateError},
    time::Tick,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Line {
    pub(crate) selected: bool,
    pub(crate) low: bool,
    pub(crate) ten: bool,
    pub(crate) pec: u8,
    pub(crate) pending_ack: bool,
    pub(crate) held: bool,
    pub(crate) alert_low: bool,
    timeout: Option<Tick>,
    stretch_start: Option<Tick>,
    extended: u64,
    host: Option<Box<Host>>,
}
impl Line {
    pub(crate) fn has_host(&self) -> bool {
        self.host.is_some()
    }
    pub(crate) fn feed(&mut self, b: u8) {
        self.pec ^= b;
        for _ in 0..8 {
            self.pec = (self.pec << 1) ^ if self.pec & 128 != 0 { 7 } else { 0 };
        }
    }
    pub(crate) fn clear(&mut self) {
        *self = Self {
            host: self.host.take(),
            ..Self::default()
        };
    }
    #[inline]
    pub(crate) fn deadline(&self, d: Option<Tick>) -> Option<Tick> {
        let mut next = d;
        if let Some(t) = self.timeout {
            next = Some(next.map_or(t, |x| x.min(t)))
        }
        if let Some(t) = self.external_due() {
            next = Some(next.map_or(t, |x| x.min(t)))
        }
        next
    }
    pub(crate) fn cancel_timer(&mut self) {
        self.timeout = None;
        self.stretch_start = None;
        self.extended = 0;
    }
    pub(crate) fn timer(
        &mut self,
        now: Tick,
        busy: bool,
        low: bool,
        master: bool,
        a: Option<u64>,
        b: Option<u64>,
        idle: bool,
    ) -> bool {
        if self.timeout.is_some_and(|d| d <= now) {
            self.timeout = None;
            self.stretch_start = None;
            return true;
        }
        if !low {
            if let Some(t) = self.stretch_start.take() {
                self.extended = self.extended.saturating_add(now.0.saturating_sub(t.0));
                self.timeout = None;
            }
            if master || !busy {
                self.extended = 0
            }
            if idle && !busy {
                if self.timeout.is_none() {
                    self.timeout = a.and_then(|n| now.0.checked_add(n).map(Tick))
                }
            } else {
                self.timeout = None
            }
        } else {
            let start = *self.stretch_start.get_or_insert(now);
            self.timeout = a
                .filter(|_| !idle)
                .into_iter()
                .chain(b.map(|n| n.saturating_sub(self.extended)))
                .min()
                .and_then(|n| start.0.checked_add(n).map(Tick));
        }
        false
    }
    pub(crate) fn resume(&mut self, now: Tick) {
        if let Some(h) = &mut self.host {
            h.clock.resume(now.0.saturating_add(h.offset))
        }
    }
    pub(crate) fn validate(&self) -> Result<(), StateError> {
        if let Some(h) = &self.host {
            h.clock.validate_restored()?;
            if h.x.request.validate().is_err()
                || h.x.written > h.x.request.write.len()
                || h.clock.phase().is_some() == h.done.is_some()
            {
                return Err(StateError::InvalidState("I2C transfer".into()));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Host {
    clock: Clock,
    queued: std::collections::VecDeque<(Tick, I2cResult)>,
    contending: bool,
    x: External,
    reading: bool,
    retry: Option<Event>,
    done: Option<Tick>,
    offset: u64,
}
impl Host {
    fn deadline(&self) -> Option<Tick> {
        self.clock
            .next_event()
            .map(|t| Tick(t.saturating_sub(self.offset)))
    }
}
impl Line {
    pub(crate) fn external_due(&self) -> Option<Tick> {
        self.host.as_ref()?.deadline()
    }
    pub(crate) fn elapsed(&mut self, delta: u64) {
        if let Some(h) = &mut self.host {
            h.offset = h.offset.saturating_add(delta)
        }
    }
}
pub trait Endpoint: I2cBus {
    fn line(&mut self) -> &mut Line;
    fn due(&mut self) -> &mut Option<Tick>;
    fn drive(&self) -> Option<Event>;
    fn lose(&mut self, error: bool);
    fn read_ack(&self) -> bool;
    fn sync_port(&mut self, now: Tick, port: &mut impl I2cBus);
}
pub fn submit<T: Endpoint>(
    ips: &mut [T],
    x: I2cTransfer,
    now: Tick,
    hz: u64,
) -> Result<usize, InputError> {
    x.validate()?;
    let i = usize::from(x.bus).wrapping_sub(1);
    let ip = ips
        .get_mut(i)
        .ok_or_else(|| InputError::InvalidArgument("I2C bus".into()))?;
    if ip.line().host.as_ref().is_some_and(|h| h.done.is_none()) {
        return Err(InputError::Unsupported("I2C bus busy".into()));
    }
    let mut clock = Clock::default();
    clock
        .claim(Owner::External, hz as u32, x.hz)
        .map_err(|e| InputError::InvalidArgument(e.into()))?;
    clock.schedule(now.0, Start);
    let mut queued = std::collections::VecDeque::new();
    if let Some(old) = ip.line().host.take() {
        queued = old.queued;
        queued.push_back((old.done.unwrap(), old.x.output));
    }
    ip.line().host = Some(Box::new(Host {
        queued,
        contending: false,
        clock,
        retry: None,
        reading: x.write.is_empty() && x.read > 0,
        x: External {
            output: I2cResult {
                bus: x.bus,
                ..Default::default()
            },
            request: x,
            written: 0,
        },
        done: None,
        offset: 0,
    }));
    Ok(i)
}
pub fn result<T: Endpoint>(ips: &mut [T]) -> Option<I2cResult> {
    let (_, ip) = ips
        .iter_mut()
        .filter_map(|ip| {
            let h = ip.line().host.as_ref()?;
            let at = h.queued.front().map(|p| p.0).or(h.done)?;
            Some((at, ip))
        })
        .min_by_key(|p| p.0)?;
    let h = &mut ip.line().host;
    if let Some((_, r)) = h.as_mut()?.queued.pop_front() {
        return Some(r);
    }
    Some(h.take()?.x.output)
}
fn exchange(peer: &mut dyn I2cBus, event: Event) -> Reply {
    let ack = match event {
        Start | Restart => {
            peer.start();
            true
        }
        Address(a, r) => peer.address(a, r),
        Write(b) => peer.write(b),
        Read => return Reply::Byte(peer.read()),
        Ack(a) => {
            peer.master_ack(a);
            true
        }
        Stop => {
            peer.stop();
            true
        }
    };
    if ack { Reply::Ack } else { Reply::Nack }
}
pub(crate) fn host(ip: &mut impl Endpoint, now: Tick, peer: &mut dyn I2cBus) {
    let Some(mut h) = ip.line().host.take() else {
        return;
    };
    let now = Tick(now.0.saturating_add(h.offset));
    if h.clock.phase() == Some(Start) && ip.drive() == Some(Start) {
        h.contending = true
    }
    while let Some(at) = h.clock.next_event() {
        let local = Tick(at.saturating_sub(h.offset));
        let event = h.retry.unwrap_or_else(|| h.clock.phase().unwrap());
        if h.contending && !matches!(event, Ack(_)) {
            if let Some(due) = ip.due() {
                if *due > local {
                    h.clock.defer(due.0 - local.0);
                    break;
                }
                *due = local;
            } else if at <= now.0 {
                h.clock.defer(now.0 - at + 1);
                break;
            }
        }
        if at > now.0 {
            break;
        }
        if ip.stretched() && !matches!(event, Ack(_)) {
            h.clock.hold(event);
            break;
        }
        if !h.contending
            && event == Start
            && matches!(ip.drive(), Some(Address(..) | Read | Write(_)))
        {
            ip.lose(true);
        }
        h.retry = None;
        h.clock.take_due(at);
        let mut reply = Reply::Ack;
        if h.contending && !matches!(event, Ack(_)) {
            let drive = ip.drive().unwrap();
            if drive == event || (drive == Start && event == Restart) {
                reply = exchange(peer, event);
                let controller_ack = ip.read_ack();
                ip.sync_port(local, &mut reply);
                if event == Read {
                    let host_ack = h.x.output.bytes.len() + 1 < h.x.request.read as usize;
                    peer.master_ack(controller_ack || host_ack);
                    if host_ack && !controller_ack {
                        ip.lose(false);
                        h.contending = false
                    }
                    if controller_ack && !host_ack {
                        h.done = Some(Tick(at));
                        h.clock.release();
                        break;
                    }
                }
            } else if let (Some(x), Some(y)) = (bits(drive), bits(event)) {
                if x < y {
                    h.done = Some(Tick(at));
                    h.clock.release();
                    break;
                }
                ip.lose(false);
                h.contending = false;
            } else {
                ip.lose(true);
                h.done = Some(Tick(at));
                h.clock.release();
                break;
            }
        }
        if !h.contending && !matches!(reply, Reply::Byte(_)) {
            reply = exchange(ip, event);
            if !ip.defer_ack() {
                let external = exchange(peer, event);
                reply = match (reply, external) {
                    (Reply::Byte(x), Reply::Byte(y)) => Reply::Byte(x & y),
                    (Reply::Nack, Reply::Ack) => Reply::Ack,
                    (r, _) => r,
                };
                peer.timing(local);
            }
        }
        if matches!(event, Write(_)) && ip.defer_ack() {
            h.retry = Some(event);
            h.clock.hold(Ack(true));
            ip.timing(Tick(at.saturating_sub(h.offset)));
            break;
        }
        if let Some(next) = h.x.advance(&mut h.reading, event, reply) {
            ip.timing(Tick(at.saturating_sub(h.offset)));
            if ip.stretched() && !matches!(next, Ack(_)) {
                h.clock.hold(next);
                break;
            }
            h.clock.schedule(at, next)
        } else {
            h.done = Some(Tick(at));
            h.clock.release();
            break;
        }
    }
    ip.line().host = Some(h);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Wire {
    ends: [(u8, [u16; 2]); 2],
    #[serde(skip)]
    connected: bool,
}
impl Wire {
    pub fn new(
        a: (u8, [u16; 2]),
        b: (u8, [u16; 2]),
        count: usize,
    ) -> Result<Box<Self>, InputError> {
        let ends = [a, b];
        if a.0 == b.0 || ends.iter().any(|e| e.0 == 0 || e.0 as usize > count) {
            return Err(InputError::InvalidArgument("I2C wiring".into()));
        }
        Ok(Box::new(Self {
            ends,
            connected: false,
        }))
    }
    pub fn refresh(&mut self, linked: impl Fn(usize, u16, BusSignal) -> bool) {
        self.connected = self.ends.iter().all(|&(n, [scl, sda])| {
            n != 0
                && linked(n as usize - 1, scl, BusSignal::Scl)
                && linked(n as usize - 1, sda, BusSignal::Sda)
        });
    }
}
fn bits(e: Event) -> Option<u8> {
    match e {
        Address(a, r) => Some(a << 1 | u8::from(r)),
        Write(b) => Some(b),
        Ack(a) => Some(u8::from(!a)),
        _ => None,
    }
}

// Both contenders observe one transfer. Deliver each component callback only once.
struct Targets<'a, T> {
    ports: [&'a mut I2cPort; 2],
    slave: Option<&'a mut T>,
    reply: Reply,
}
impl<T: I2cBus> Targets<'_, T> {
    fn ack(&mut self, ack: bool) -> bool {
        self.reply = if ack { Reply::Ack } else { Reply::Nack };
        ack
    }
}
impl<T: I2cBus> I2cBus for Targets<'_, T> {
    fn start(&mut self) {
        for p in &mut self.ports {
            p.start()
        }
        if let Some(s) = &mut self.slave {
            s.start()
        }
    }
    fn address(&mut self, a: u8, r: bool) -> bool {
        let ack = self.ports[0].address(a, r)
            | self.ports[1].address(a, r)
            | self.slave.as_mut().is_some_and(|s| s.address(a, r));
        self.ack(ack)
    }
    fn write(&mut self, b: u8) -> bool {
        let ack = self.slave.as_mut().is_some_and(|s| s.write(b));
        if self.defer_ack() {
            return false;
        }
        let ack = ack | self.ports[0].write(b) | self.ports[1].write(b);
        self.ack(ack)
    }
    fn read(&mut self) -> u8 {
        let b = self.ports[0].read()
            & self.ports[1].read()
            & self.slave.as_mut().map_or(255, |s| s.read());
        self.reply = Reply::Byte(b);
        b
    }
    fn master_ack(&mut self, ack: bool) {
        for p in &mut self.ports {
            p.master_ack(ack)
        }
        if let Some(s) = &mut self.slave {
            s.master_ack(ack)
        }
    }
    fn stop(&mut self) {
        for p in &mut self.ports {
            p.stop()
        }
        if let Some(s) = &mut self.slave {
            s.stop()
        }
    }
    fn stretched(&self) -> bool {
        self.slave.as_ref().is_some_and(|s| s.stretched())
    }
    fn defer_ack(&self) -> bool {
        self.slave.as_ref().is_some_and(|s| s.defer_ack())
    }
    fn timing(&mut self, now: Tick) {
        if let Some(s) = &mut self.slave {
            s.timing(now)
        }
    }
    fn stretch_cycles(&mut self) -> u32 {
        self.ports[0]
            .stretch_cycles()
            .max(self.ports[1].stretch_cycles())
    }
}
impl I2cBus for Reply {
    fn start(&mut self) {}
    fn address(&mut self, _: u8, _: bool) -> bool {
        *self == Reply::Ack
    }
    fn write(&mut self, _: u8) -> bool {
        *self == Reply::Ack
    }
    fn read(&mut self) -> u8 {
        if let Reply::Byte(b) = self { *b } else { 255 }
    }
    fn master_ack(&mut self, _: bool) {}
    fn stop(&mut self) {}
}
pub fn sync<T: Endpoint>(
    ips: &mut [T],
    i: usize,
    now: Tick,
    ports: &mut [I2cPort],
    wire: Option<&Wire>,
) -> Option<usize> {
    if let Some(w) = wire.filter(|w| w.connected)
        && let Some(k) = w.ends.iter().position(|e| e.0 as usize == i + 1)
        && let Some(j) = usize::from(w.ends[1 - k].0).checked_sub(1)
        && let Ok([m, s]) = ips.get_disjoint_mut([i, j])
        && let Ok(ports) = ports.get_disjoint_mut([i, j])
    {
        if m.due().is_some_and(|d| d <= now)
            && let (Some(a), Some(b)) = (m.drive(), s.drive())
            && let (Some(t), Some(u)) = (*m.due(), *s.due())
        {
            let at = t.max(u);
            *m.due() = Some(at);
            *s.due() = Some(at);
            if at > now {
                return Some(j);
            }
            if a == b {
                let mut bus = Targets::<T> {
                    ports,
                    slave: None,
                    reply: Reply::Ack,
                };
                let (ack_m, ack_s) = (m.read_ack(), s.read_ack());
                if a == Read && ack_s && !ack_m {
                    s.sync_port(at, &mut bus);
                    m.sync_port(at, &mut bus.reply);
                    m.lose(false);
                } else {
                    m.sync_port(at, &mut bus);
                    s.sync_port(at, &mut bus.reply);
                    if a == Read && ack_m && !ack_s {
                        s.lose(false)
                    }
                }
                return Some(j);
            }
            if let (Some(x), Some(y)) = (bits(a), bits(b)) {
                // The first differing MSB driven high loses to SDA low.
                if x > y {
                    m.lose(false);
                    s.sync_port(
                        at,
                        &mut Targets {
                            ports,
                            slave: Some(m),
                            reply: Reply::Ack,
                        },
                    );
                    return Some(j);
                }
                s.lose(false);
            } else {
                m.lose(true);
                s.lose(true);
                return Some(j);
            }
        }
        m.sync_port(
            now,
            &mut Targets {
                ports,
                slave: Some(s),
                reply: Reply::Ack,
            },
        );
        return Some(j);
    }
    ips[i].sync_port(now, &mut ports[i]);
    None
}
