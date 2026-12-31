//! Shared byte boundaries for firmware and scenario masters.
use super::i2c::I2cBus;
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
    fn drive(&self) -> Option<Event>;
    fn lose(&mut self, error: bool);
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
    if ip.line().host.is_some() {
        return Err(InputError::Unsupported("I2C bus busy".into()));
    }
    let mut clock = Clock::default();
    clock
        .claim(Owner::External, hz as u32, x.hz)
        .map_err(|e| InputError::InvalidArgument(e.into()))?;
    clock.schedule(now.0, Start);
    ip.line().host = Some(Box::new(Host {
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
        .filter_map(|ip| Some((ip.line().host.as_ref()?.done?, ip)))
        .min_by_key(|p| p.0)?;
    Some(ip.line().host.take()?.x.output)
}
pub(crate) fn host(ip: &mut impl Endpoint, now: Tick) {
    let Some(mut h) = ip.line().host.take() else {
        return;
    };
    let now = Tick(now.0.saturating_add(h.offset));
    while let Some(at) = h.clock.next_event().filter(|t| *t <= now.0) {
        let event = h.retry.take().unwrap_or_else(|| h.clock.phase().unwrap());
        if ip.stretched() && !matches!(event, Ack(_)) {
            h.clock.hold(event);
            break;
        }
        h.clock.take_due(at);
        let ack = match event {
            Start | Restart => {
                ip.start();
                true
            }
            Address(a, r) => ip.address(a, r),
            Write(b) => ip.write(b),
            Read => true,
            Ack(a) => {
                ip.master_ack(a);
                true
            }
            Stop => {
                ip.stop();
                true
            }
        };
        if matches!(event, Write(_)) && ip.defer_ack() {
            h.retry = Some(event);
            h.clock.hold(Ack(true));
            ip.timing(Tick(at.saturating_sub(h.offset)));
            break;
        }
        let reply = if event == Read {
            Reply::Byte(ip.read())
        } else if ack {
            Reply::Ack
        } else {
            Reply::Nack
        };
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
pub fn sync<T: Endpoint>(
    ips: &mut [T],
    i: usize,
    now: Tick,
    port: &mut impl I2cBus,
    wire: Option<&Wire>,
) -> Option<usize> {
    if let Some(w) = wire.filter(|w| w.connected)
        && let Some(k) = w.ends.iter().position(|e| e.0 as usize == i + 1)
        && let Some(j) = usize::from(w.ends[1 - k].0).checked_sub(1)
        && let Ok([m, s]) = ips.get_disjoint_mut([i, j])
    {
        if let (Some(a), Some(b)) = (m.drive(), s.drive()) {
            if let (Some(x), Some(y)) = (bits(a), bits(b)) {
                // The first differing MSB driven high loses to SDA low.
                if x > y {
                    m.lose(false);
                    return Some(j);
                }
                if y > x {
                    s.lose(false)
                }
            } else if a != b && !matches!((a, b), (Start, Address(..)) | (Address(..), Start)) {
                m.lose(true);
                s.lose(true);
                return Some(j);
            }
        }
        if s.drive().is_some() {
            m.sync_port(now, port)
        } else {
            m.sync_port(now, s)
        }
        return Some(j);
    }
    ips[i].sync_port(now, port);
    None
}
