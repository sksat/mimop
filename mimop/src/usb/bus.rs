//! Deadlines in 12 MHz ticks. At a tie service line changes, frame, then
//! transaction. Controllers apply DMA and recompute interrupt levels last.
use super::{Pid, UsbDevicePort};
use serde::{Deserialize, Serialize};
pub type Packet = super::Payload<1024>;
pub type Token = super::WireToken<1024>;
pub type Kind = super::WireKind<1024>;
pub type Answer = super::WireAnswer<1024>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Speed {
    Low,
    Full,
    High,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Endpoint {
    Control,
    Bulk,
    Interrupt,
    Isochronous,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    Root,
    Hub { address: u8, port: u8 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Idle,
    Token,
    Handshake,
    Data,
}
impl Speed {
    pub fn limit(self, e: Endpoint) -> Option<usize> {
        use Endpoint::*;
        Some(match (self, e) {
            (Self::Low, Bulk | Isochronous) => return None,
            (Self::Low, _) => 8,
            (Self::Full, Isochronous) => 1023,
            (Self::High, Bulk) => 512,
            (Self::High, Interrupt | Isochronous) => 1024,
            _ => 64,
        })
    }
    pub fn accepts<const N: usize>(self, e: Endpoint, p: &super::Payload<N>) -> bool {
        self.limit(e)
            .is_some_and(|n| p.valid() && p.bytes().len() <= n)
    }
    fn interval(self) -> u64 {
        if self == Self::High { 1500 } else { 12000 }
    }
}

impl<const N: usize> super::WireToken<N> {
    fn valid(self, s: Speed, e: Endpoint) -> bool {
        self.address < 128
            && self.ep < 16
            && (self.ep != 0 || e == Endpoint::Control)
            && s.limit(e).is_some()
            && match self.kind {
                super::WireKind::Setup(pid, _) => pid == Pid::Data0 && e == Endpoint::Control,
                super::WireKind::Out(_, p) => s.accepts(e, &p),
                super::WireKind::In => true,
            }
    }
}

/// Adapt the existing FS controllers without widening their FIFO or saved state.
pub fn exchange<D: UsbDevicePort + ?Sized>(d: &mut D, at: u64, e: Endpoint, t: Token) -> Answer {
    if !t.valid(d.speed(), e) {
        return Answer::Silent;
    }
    if e == Endpoint::Isochronous {
        return iso_packet(d, at, t);
    }
    let kind = match t.kind {
        Kind::In => super::Kind::In,
        Kind::Setup(pid, b) => super::Kind::Setup(pid, b),
        Kind::Out(pid, p) => match super::Packet::new(p.bytes()) {
            Some(p) => super::Kind::Out(pid, p),
            None => return Answer::Stall,
        },
    };
    match d.token(
        at,
        super::Token {
            address: t.address,
            ep: t.ep,
            kind,
        },
    ) {
        super::Answer::Data(pid, p) => Answer::Data(pid, Packet::new(p.bytes()).unwrap()),
        super::Answer::Ack => Answer::Ack,
        super::Answer::Nak => Answer::Nak,
        super::Answer::Stall => Answer::Stall,
        super::Answer::Silent => Answer::Silent,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Flight {
    at: u64,
    route: Route,
    ep: Endpoint,
    token: Token,
    ack: bool,
    answer: Option<Answer>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bus<D> {
    pub device: D,
    frame: u64,
    now: u64,
    plugged: bool,
    powered: bool,
    suspended: bool,
    flight: Option<Box<Flight>>,
    result: Option<Box<Answer>>,
}
impl<D: UsbDevicePort> Bus<D> {
    pub fn new(device: D) -> Self {
        let frame = device.speed().interval();
        Self {
            device,
            frame,
            now: 0,
            plugged: true,
            powered: true,
            suspended: false,
            flight: None,
            result: None,
        }
    }
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), &'static str>
    where
        D: serde::de::DeserializeOwned,
    {
        let (mut candidate, tail): (Self, _) =
            postcard::take_from_bytes(bytes).map_err(|_| "invalid USB checkpoint")?;
        if !tail.is_empty() || !candidate.valid() {
            return Err("invalid USB state");
        }
        *self = candidate;
        Ok(())
    }
    pub fn set_lines(&mut self, at: u64, plugged: bool, powered: bool) {
        if self.plugged != plugged || self.powered != powered {
            self.plugged = plugged;
            self.powered = powered;
            self.reset(at)
        }
    }
    pub fn phase(&self) -> Phase {
        match self.flight.as_deref() {
            None => Phase::Idle,
            Some(f) if f.answer.is_none() => Phase::Token,
            Some(f) if f.ep == Endpoint::Isochronous => Phase::Data,
            _ => Phase::Handshake,
        }
    }
    // A high-speed hub owns the downstream handshake until complete-split.
    fn direct(&mut self, route: Route) -> Option<&mut dyn UsbDevicePort> {
        let high = self.device.speed() == Speed::High;
        self.device
            .route(route)
            .filter(|d| !high || d.speed() == Speed::High)
    }
    pub fn submit(
        &mut self,
        at: u64,
        route: Route,
        ep: Endpoint,
        token: Token,
        ack: bool,
    ) -> Result<(), &'static str> {
        if at < self.now
            || !self.plugged
            || !self.powered
            || self.flight.is_some()
            || self.result.is_some()
            || self.suspended
            || !self.device.pull_up()
        {
            return Err("USB port not ready");
        }
        let d = self
            .direct(route)
            .ok_or("invalid USB route or split required")?;
        if !token.valid(d.speed(), ep) {
            return Err("invalid USB token");
        }
        self.flight = Some(Box::new(Flight {
            at,
            route,
            ep,
            token,
            ack,
            answer: None,
        }));
        Ok(())
    }
    pub fn take_result(&mut self) -> Option<Answer> {
        self.result.take().map(|a| *a)
    }
    pub fn reset(&mut self, at: u64) {
        self.now = at;
        self.flight = None;
        self.result = None;
        self.suspended = false;
        self.device.bus_reset(at);
        self.frame = at.saturating_add(self.device.speed().interval())
    }
    pub fn suspend(&mut self, at: u64) -> Result<(), &'static str> {
        if self.flight.is_some() {
            return Err("USB transaction active");
        }
        self.now = at;
        self.suspended = true;
        self.device.suspend(at);
        Ok(())
    }
    pub fn resume(&mut self, at: u64) {
        self.suspended = false;
        self.now = at;
        self.device.resume(at);
        self.frame = at.saturating_add(self.device.speed().interval())
    }
    pub fn next_due(&self) -> Option<u64> {
        if !self.plugged || !self.powered {
            return None;
        }
        if self.suspended && self.device.remote_wake() {
            return Some(self.now);
        }
        let active = !self.suspended && self.device.pull_up();
        [
            self.device.next_event(),
            active.then_some(self.frame),
            self.flight.as_ref().map(|f| f.at),
        ]
        .into_iter()
        .flatten()
        .filter(|t| *t != u64::MAX)
        .min()
    }
    pub fn run_until(&mut self, end: u64) {
        while self.next_due().is_some_and(|t| t <= end) {
            self.step_one();
        }
    }
    pub fn step_one(&mut self) {
        let Some(at) = self.next_due() else { return };
        self.now = at;
        if self.device.next_event() == Some(at) {
            self.device.service(at)
        }
        if self.suspended && self.device.remote_wake() {
            self.resume(at)
        }
        if self.frame == at && self.device.pull_up() && !self.suspended {
            let speed = self.device.speed();
            if speed != Speed::Low {
                self.device.microframe(
                    at,
                    ((at / 12000) & 2047) as u16,
                    ((at % 12000) / 1500) as u8,
                )
            }
            self.frame = at.saturating_add(speed.interval());
        }
        let Some(f) = self.flight.as_mut().filter(|f| f.at == at) else {
            return;
        };
        let Some(d) = self.device.route(f.route).filter(|d| d.pull_up()) else {
            self.flight = None;
            self.result = Some(Box::new(Answer::Silent));
            return;
        };
        if let Some(mut a) = f.answer {
            if f.ep == Endpoint::Isochronous {
                if matches!(f.token.kind, Kind::Out(..)) {
                    a = d.transaction(at, f.ep, f.token)
                }
            } else if matches!(a, Answer::Ack | Answer::Data(..)) {
                d.handshake(at, f.ack)
            }
            self.result = Some(Box::new(a));
            self.flight = None;
            return;
        }
        let iso = f.ep == Endpoint::Isochronous;
        let a = if iso && matches!(f.token.kind, Kind::Out(..)) {
            Answer::Silent
        } else {
            d.transaction(at, f.ep, f.token)
        };
        let len = match (f.token.kind, a) {
            (Kind::Setup(..), _) => 8,
            (Kind::Out(_, p), _) | (_, Answer::Data(_, p)) => p.bytes().len(),
            _ => 0,
        };
        let bits = (if iso { 72 } else { 93 }) + 8 * len as u64;
        f.at = at.saturating_add(match d.speed() {
            Speed::Low => bits * 8,
            Speed::Full => bits,
            Speed::High => bits.div_ceil(40),
        });
        f.answer = Some(a);
    }
    pub fn valid(&mut self) -> bool {
        let high = self.device.speed() == Speed::High;
        self.device.valid_port()
            && (self.suspended || self.frame >= self.now)
            && self.frame != 0
            && self.frame < u64::MAX
            && self.flight.as_ref().is_none_or(|f| {
                self.powered
                    && self.plugged
                    && f.at >= self.now
                    && f.at < u64::MAX
                    && self.result.is_none()
                    && !self.suspended
                    && self.device.route(f.route).is_some_and(|d| {
                        (!high || d.speed() == Speed::High)
                            && f.token.valid(d.speed(), f.ep)
                            && match f.answer {
                                Some(Answer::Data(_, p)) => {
                                    f.token.kind == Kind::In && d.speed().accepts(f.ep, &p)
                                }
                                Some(Answer::Ack) => {
                                    f.token.kind != Kind::In && f.ep != Endpoint::Isochronous
                                }
                                Some(Answer::Stall | Answer::Nak) => f.ep != Endpoint::Isochronous,
                                _ => true,
                            }
                    })
            })
            && !matches!(self.result.as_deref(),Some(Answer::Data(_,p)) if !p.valid())
    }
}

/// Keep small packets inline on legacy controllers. The shared admission
/// rules also apply when the host already has a controller-sized packet.
pub fn fs_transaction<D: UsbDevicePort + ?Sized>(
    d: &mut D,
    at: u64,
    e: Endpoint,
    t: super::Token,
) -> super::Answer {
    if !t.valid(d.speed(), e) {
        return super::Answer::Silent;
    }
    if e != Endpoint::Isochronous {
        return d.token(at, t);
    }
    iso_packet(d, at, t)
}

fn iso_packet<D: UsbDevicePort + ?Sized, const N: usize>(
    d: &mut D,
    at: u64,
    t: super::WireToken<N>,
) -> super::WireAnswer<N> {
    use super::{Payload, WireAnswer, WireKind};
    let input = t.kind == WireKind::In;
    let mut p = match t.kind {
        WireKind::Out(_, p) => p,
        _ => Payload::default(),
    };
    let n = if input {
        N.min(d.speed().limit(Endpoint::Isochronous).unwrap_or(0))
    } else {
        p.bytes().len()
    };
    match iso(
        d,
        at,
        t.address,
        t.ep | if input { 128 } else { 0 },
        &mut p.data[..n],
    ) {
        Some(len) if input => WireAnswer::Data(Pid::Data0, Payload::new(&p.data[..len]).unwrap()),
        _ => WireAnswer::Silent,
    }
}

/// A borrowed buffer also expresses the host's receive capacity.
pub(crate) fn iso<D: UsbDevicePort + ?Sized>(
    d: &mut D,
    at: u64,
    address: u8,
    endpoint: u8,
    data: &mut [u8],
) -> Option<usize> {
    if address >= 128
        || !(1..16).contains(&(endpoint & 127))
        || data.len() > d.speed().limit(Endpoint::Isochronous)?
    {
        return None;
    }
    d.iso(at, address, endpoint, data)
        .filter(|&n| n <= data.len())
}
#[cfg(test)]
#[path = "bus_tests.rs"]
mod tests;
