//! Deterministic single-device full-speed host with a CDC ACM stream.
//!
//! Schedule in absolute 12 MHz bus bits. At a shared timestamp apply
//! firmware changes before the poll. Never cache a skipped slot across
//! a device change. Negative responses take effect at the poll and leave
//! the rest of that slot idle. DATA and ACK commit at a separate deadline.
//! Silent and NAK responses retry on the next turn, with no retry limit.
//! The serial queues preserve bytes across resets and disconnects.
use crate::{
    state::{RestoreState, StateError},
    usb::*,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
mod descriptor;
use descriptor::Cdc;
mod raw;
pub use raw::Transfer;
mod control;
use control::*;
#[cfg(test)]
pub(crate) mod tests;

// 100 ms attach debounce, 10 ms reset, 10 ms recovery. SOF starts
// after reset. Address recovery occupies two whole frames.
const DIRECTION_IN: u8 = 0x80;
const FRAME: u64 = 12000;
const DEBOUNCE: u64 = 100 * FRAME;
const RESET: u64 = 10 * FRAME;
// SOF: 35 bits plus gap. Reserve one worst-case slot per pipe,
// control first, then ascending endpoint number (OUT wins ties).
// Slots include stuffing margin. Unused time stays idle, no catch-up bursts.
const FIRST: u64 = 40;
const SLOT: u64 = 700;
// Pace writes twice per frame. TinyUSB can defer bulk IN near EOF
// (RP2040 §B.5.5) and queues a ZLP after full packets.
const OUT_PERIOD: u8 = 8;
const COUNT: u8 = ((FRAME - FIRST) / SLOT) as u8;
fn pipe(slot: u8) -> u8 {
    if slot == 0 { 0 } else { 1 + (slot - 1) % 2 }
}
fn offset(slot: u8) -> u64 {
    FIRST + SLOT * u64::from(slot)
}

/// Nominal length of a virtual transaction in bus bit periods.
pub fn duration(t: Token, a: Answer) -> u64 {
    // Nominal bits without stuffing: token 35, handshake 19, two
    // 2-bit turnarounds, DATA framing 35 plus payload.
    let len = match (t.kind, a) {
        (Kind::Setup(..), _) => 8,
        (Kind::Out(_, p), _) | (_, Answer::Data(_, p)) => p.bytes().len(),
        _ => 0,
    };
    93 + 8 * len as u64
}

pub use crate::usb::Status;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Flight {
    at: u64,
    token: Token,
    answer: Answer,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    #[serde(with = "raw")]
    raw: Box<raw::Raw>,
    frame: u64,
    number: u16,
    cursor: u8,
    control_at: u64,
    pending: Option<Flight>,
    control: Control,
    cdc: Option<Cdc>,
    address: u8,
    configuration: u8,
    input_pid: Pid,
    output_pid: Pid,
    halted: VecDeque<u8>,
    dtr_low: bool,
    tx: VecDeque<u8>,
    rx: VecDeque<u8>,
}
impl Host {
    pub fn status(&self) -> Status {
        self.raw.status
    }
    /// Number of additional ACM functions to warn about at the session boundary.
    pub fn extra_functions(&self) -> u8 {
        self.cdc.map_or(0, |c| c.extra)
    }
    pub fn send_capacity(&self) -> usize {
        USB_PENDING - self.tx.len()
    }
    pub fn send(&mut self, bytes: &[u8]) -> usize {
        let n = bytes.len().min(self.send_capacity());
        self.tx.extend(&bytes[..n]);
        n
    }
    pub fn receive(&mut self) -> impl Iterator<Item = u8> + '_ {
        self.rx.drain(..)
    }
    pub fn set_dtr(&mut self, high: bool) {
        self.dtr_low = !high;
        self.schedule_control();
    }
    fn schedule_control(&mut self) {
        if self.control.request == Request::Idle
            && let Some(&endpoint) = self.halted.front()
        {
            self.start(Request::ClearHalt(endpoint));
            return;
        }
        if self.raw.status == Status::Ready
            && self.control.request == Request::Idle
            && self.control.lines == self.dtr_low
        {
            self.start(Request::Lines);
        }
    }
    fn detach(&mut self) {
        *self = Self {
            tx: std::mem::take(&mut self.tx),
            rx: std::mem::take(&mut self.rx),
            dtr_low: self.dtr_low,
            ..Default::default()
        };
    }
    pub fn reset(&mut self, d: &mut impl UsbDevicePort, at: u64) {
        self.detach();
        if d.pull_up() {
            d.bus_reset(at);
            self.frame = at + RESET;
            self.control_at = self.frame + 10 * FRAME;
            self.raw.status = Status::Reset;
        }
    }
    /// Stop starting transactions. One in flight still gets its handshake, then the bus idles.
    pub fn pause(&mut self) -> Result<(), &'static str> {
        if !matches!(
            self.raw.status,
            Status::Ready | Status::NoCdc | Status::Enumerating
        ) {
            return Err("USB bus not active");
        }
        self.raw.paused = true;
        Ok(())
    }
    pub fn restart(&mut self, at: u64) -> bool {
        if !self.raw.paused {
            return false;
        }
        self.raw.paused = false;
        if self.pending.is_none() {
            self.frame = at;
            self.cursor = 1;
        }
        true
    }
    pub fn discard_pending(&mut self) {
        self.pending = None
    }
    fn slot(&self, i: u8) -> Option<Token> {
        if i == 0 && self.raw.active.is_some() {
            return self
                .raw
                .token(self.address)
                .or_else(|| self.control_token());
        }
        if !matches!(self.raw.status, Status::Enumerating | Status::Ready) {
            return None;
        }
        if i == 0 {
            return self.control_token();
        }
        if self.raw.status != Status::Ready {
            return None;
        }
        let c = self.cdc?;
        let input = (pipe(i) == 1) == (c.input.ep < c.output.ep);
        if self.halted.contains(&if input {
            c.input.ep | DIRECTION_IN
        } else {
            c.output.ep
        }) {
            return None;
        }
        let (ep, kind) = if input {
            (c.input.ep, Kind::In)
        } else {
            if (i - 1) % OUT_PERIOD >= 2 || self.tx.is_empty() {
                return None;
            }
            let mut bytes = [0; 64];
            let n = self.tx.len().min(c.output.size as usize);
            for (b, x) in bytes.iter_mut().zip(&self.tx).take(n) {
                *b = *x
            }
            (
                c.output.ep,
                Kind::Out(self.output_pid, Packet::new(&bytes[..n]).unwrap()),
            )
        };
        Some(Token {
            address: self.address,
            ep,
            kind,
        })
    }
    /// Query again after every mutation, including firmware writes and stream input.
    /// Service earlier events before changing the device.
    /// SOF is always observable. Only remaining slots in this frame need inspection.
    pub fn next_due(&self, d: &impl UsbDevicePort, now: u64) -> Option<u64> {
        if !d.pull_up() {
            return (self.raw.status != Status::Detached).then_some(now);
        }
        if self.raw.status == Status::Detached {
            return Some(now);
        }
        if let Some(f) = self.pending {
            return Some(f.at);
        }
        if self.raw.paused {
            return None;
        }
        if self.cursor == 0 {
            return Some(self.frame);
        }
        let elapsed = now.saturating_sub(self.frame + FIRST).div_ceil(SLOT);
        let first = u64::from(self.cursor - 1)
            .max(elapsed)
            .min(u64::from(COUNT)) as u8;
        // One OUT period covers both pipes.
        let end = first.max(1) + OUT_PERIOD;
        for i in first..end.min(COUNT) {
            let at = self.frame + offset(i);
            if (i != 0 || at >= self.control_at)
                && (i == 0 && matches!(self.raw.active, Some(Transfer::Iso { .. }))
                    || self.slot(i).is_some_and(|t| !d.can_skip_nak(t)))
            {
                return Some(at);
            }
        }
        Some(self.frame + FRAME)
    }
    /// Inject loss at the pending handshake deadline. The next poll uses
    /// the original PID and no bytes have reached the serial stream.
    pub fn miss_ack(&mut self, d: &mut impl UsbDevicePort, at: u64) {
        if self.pending.is_some_and(|f| f.at == at) {
            self.pending = None;
            d.handshake(at, false);
        }
    }
    pub(crate) fn step_with_sof(&mut self, d: &mut impl UsbDevicePort, at: u64) -> bool {
        let before = self.number;
        self.step(d, at);
        self.cursor == 1 && self.number != before
    }

    /// Dispatch one event returned by next_due.
    pub fn step(&mut self, d: &mut impl UsbDevicePort, at: u64) {
        if !d.pull_up() {
            self.detach();
            return;
        }
        match self.raw.status {
            Status::Detached => {
                self.raw.status = Status::Debounce;
                self.frame = at + DEBOUNCE;
                return;
            }
            Status::Debounce => {
                self.reset(d, at);
                return;
            }
            Status::Reset => {
                self.raw.status = Status::Enumerating;
                self.start(Request::Probe);
            }
            _ => {}
        }
        if let Some(f) = self.pending.take() {
            let ack = match f.answer {
                Answer::Data(_, p) => p.bytes().len() <= self.limit(f.token.ep),
                Answer::Ack => true,
                _ => false,
            };
            d.handshake(at, ack);
            if !ack {
                self.raw.status = Status::Malformed;
                return;
            }
            self.complete(f);
            return;
        }
        if self.cursor == 0 || at == self.frame + FRAME {
            self.frame = at;
            self.cursor = 1;
            d.sof(at, self.number);
            self.number = (self.number + 1) & 2047;
            return;
        }
        let i = ((at - self.frame - FIRST) / SLOT) as u8;
        self.cursor = i + 2;
        if i == 0
            && let Some(Transfer::Iso { endpoint, data }) = &mut self.raw.active
        {
            self.cursor = COUNT + 1;
            let r = bus::iso(d, at, self.address, *endpoint, data)
                .map(|n| {
                    if *endpoint & 128 != 0 {
                        data[..n].to_vec()
                    } else {
                        vec![]
                    }
                })
                .ok_or(Status::Stalled);
            self.raw.finish(r);
            return;
        }
        let Some(token) = self.slot(i) else {
            return;
        };
        let answer = bus::fs_transaction(
            d,
            at,
            if token.ep == 0 {
                Endpoint::Control
            } else {
                Endpoint::Bulk
            },
            token,
        );
        match answer {
            Answer::Stall if i == 0 && self.raw.active.is_some() => {
                self.raw.finish(Err(Status::Stalled));
                self.start(Request::Idle);
                self.schedule_control();
            }
            Answer::Stall if token.ep != 0 => {
                self.halted.push_back(if token.kind == Kind::In {
                    token.ep | DIRECTION_IN
                } else {
                    token.ep
                });
                self.schedule_control();
            }
            Answer::Stall => match self.control.request {
                Request::Coding => self.start(Request::Lines),
                Request::Lines => {
                    self.raw.status = Status::Ready;
                    self.start(Request::Idle);
                    self.schedule_control();
                }
                Request::ClearHalt(_) => self.finish_clear(false),
                _ => self.raw.status = Status::Stalled,
            },
            Answer::Nak | Answer::Silent => {}
            _ => {
                self.pending = Some(Flight {
                    at: at + duration(token, answer),
                    token,
                    answer,
                })
            }
        }
    }
    fn matches_pending(&self, t: Token) -> bool {
        let Some(next) = self.slot(self.cursor - 2) else {
            return false;
        };
        if let (Kind::Out(pid, p), Kind::Out(expected, q)) = (t.kind, next.kind)
            && t.ep != 0
            && self.cursor != 2
        {
            return t.ep == next.ep
                && t.address == next.address
                && pid == expected
                && p.valid()
                && !p.bytes().is_empty()
                && q.bytes().starts_with(p.bytes());
        }
        t == next
    }
    fn limit(&self, ep: u8) -> usize {
        if ep == 0 {
            self.control.size as usize
        } else {
            if self.cursor == 2
                && let Some(Transfer::In { size, .. }) = self.raw.active
            {
                return size as usize;
            }
            self.cdc.map_or(0, |c| c.input.size as usize)
        }
    }
    fn complete(&mut self, f: Flight) {
        if f.token.ep == 0 {
            if let Err(e) = self.control_done(f) {
                self.raw.status = e
            }
            return;
        }
        if self.cursor == 2 && self.raw.active.is_some() {
            self.raw.complete(f);
            return;
        }
        match (f.token.kind, f.answer) {
            (Kind::In, Answer::Data(pid, p)) => {
                if pid == self.input_pid {
                    self.rx.extend(p.bytes());
                    self.input_pid = pid.toggle();
                }
            }
            (Kind::Out(_, p), Answer::Ack) => {
                self.tx.drain(..p.bytes().len());
                self.output_pid = self.output_pid.toggle();
            }
            _ => self.raw.status = Status::Malformed,
        }
    }
}
impl RestoreState for Host {
    fn validate_restored(&self) -> Result<(), StateError> {
        let pipes = self.cdc.is_none_or(|c| {
            [c.input, c.output]
                .iter()
                .all(|p| (1..16).contains(&p.ep) && matches!(p.size, 8 | 16 | 32 | 64))
        });
        let phase = match self.raw.status {
            Status::Detached | Status::Debounce | Status::Reset => {
                self.cursor == 0
                    && self.address == 0
                    && self.cdc.is_none()
                    && self.control == Control::default()
            }
            Status::Ready => {
                self.cdc.is_some()
                    && self.address == 1
                    && matches!(
                        self.control.request,
                        Request::Idle | Request::Raw | Request::Lines | Request::ClearHalt(_)
                    )
            }
            Status::NoCdc => {
                self.cdc.is_none() && matches!(self.control.request, Request::Idle | Request::Raw)
            }
            Status::Enumerating => self.control.request != Request::Idle,
            _ => true,
        };
        let active = matches!(
            self.raw.status,
            Status::Enumerating
                | Status::Ready
                | Status::Malformed
                | Status::Stalled
                | Status::NoCdc
        );
        if self.tx.len() > USB_PENDING
            || active != (self.cursor != 0)
            || (self.cdc.is_some() && (self.address != 1 || self.configuration == 0))
            || (self.pending.is_some()
                && !matches!(
                    self.raw.status,
                    Status::Enumerating | Status::Ready | Status::NoCdc
                ))
            || self.halted.len() > 2
            || self.halted.iter().any(|&ep| {
                self.cdc
                    .is_none_or(|c| ep != c.output.ep && ep != c.input.ep | DIRECTION_IN)
            })
            || self.halted.len() == 2 && self.halted[0] == self.halted[1]
            || self.raw.active.as_ref().is_some_and(|t| !t.valid())
            || !pipes
            || !phase
            || self.cursor > COUNT + 1
            || self.number > 2047
            || self.address > 1
            || self.frame > u64::MAX - 100 * FRAME
            || !self.valid_control()
            || self.pending.is_some_and(|f| {
                self.cursor < 2
                    || self.frame + offset(self.cursor - 2) + duration(f.token, f.answer) != f.at
                    || !self.matches_pending(f.token)
                    || !matches!(f.answer, Answer::Ack | Answer::Data(..))
                    || matches!(f.answer,Answer::Data(_,p) if !p.valid())
            })
        {
            return Err(StateError::InvalidState("USB host".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
