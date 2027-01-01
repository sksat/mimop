//! Virtual devices for firmware-driven hosts.
#[path = "hub.rs"]
mod hub;
#[cfg(test)]
#[path = "models_tests.rs"]
mod models_tests;
#[path = "storage.rs"]
mod storage;
use crate::usb::{Answer, Kind, Packet, Pid, Token, UsbDevicePort};
use crate::usb::{Route, Speed};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const REPORT: &[u8] = &[
    5, 1, 9, 6, 0xa1, 1, 5, 7, 0x19, 224, 0x29, 231, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 8, 0x81, 2,
    0x95, 1, 0x75, 8, 0x81, 1, 0x95, 6, 0x75, 8, 0x15, 0, 0x25, 101, 5, 7, 0x19, 0, 0x29, 101,
    0x81, 0, 0xc0,
];
const HID: &[u8] = &[
    9,
    2,
    34,
    0,
    1,
    1,
    0,
    160,
    25,
    9,
    4,
    0,
    0,
    1,
    3,
    1,
    1,
    0,
    9,
    33,
    17,
    1,
    0,
    1,
    34,
    REPORT.len() as u8,
    0,
    7,
    5,
    129,
    3,
    8,
    0,
    10,
];
const CDC: &[u8] = &[
    9, 2, 67, 0, 2, 1, 0, 128, 25, 9, 4, 0, 0, 1, 2, 2, 1, 0, 5, 36, 0, 16, 1, 5, 36, 1, 0, 1, 4,
    36, 2, 2, 5, 36, 6, 0, 1, 7, 5, 129, 3, 8, 0, 16, 9, 4, 1, 0, 2, 10, 0, 0, 0, 7, 5, 2, 2, 64,
    0, 0, 7, 5, 130, 2, 64, 0, 0,
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    disk: Option<Box<storage::Disk>>,
    ports: Vec<hub::Port>,
    high: bool,
    suspended: bool,
    wake: bool,
    idle: u8,
    last_report: u64,
    repeat: bool,
    protocol: u8,
    report: [u8; 8],
    lines: u8,
    keyboard: bool,
    stream: bool,
    address: u8,
    configured: bool,
    setup: Option<[u8; 8]>,
    reply: Vec<u8>,
    control: Pid,
    input: VecDeque<Packet>,
    output: Vec<u8>,
    rx: Pid,
    tx: Pid,
    pending: Option<Token>,
    line: [u8; 7],
    frame: Option<u16>,
}
impl Peer {
    /// A low-speed boot keyboard with interrupt IN on EP1.
    pub fn keyboard() -> Self {
        Self {
            keyboard: true,
            protocol: 1,
            ..Self::default()
        }
    }
    /// Full-speed CDC ACM with bulk IN and OUT on EP2.
    pub fn cdc() -> Self {
        Self {
            line: [0, 194, 1, 0, 0, 0, 8],
            ..Self::default()
        }
    }
    /// Full-speed vendor interface with 64-byte isochronous IN and OUT on EP2.
    pub fn isochronous() -> Self {
        Self {
            stream: true,
            ..Self::default()
        }
    }
    pub fn low_speed(&self) -> bool {
        self.keyboard
    }
    pub fn last_frame(&self) -> Option<u16> {
        self.frame
    }
    /// Queue one boot report, bulk packet or isochronous packet.
    pub fn enqueue(&mut self, data: &[u8]) -> Result<(), &'static str> {
        if self.disk.is_some() || !self.ports.is_empty() || self.input.len() >= 64 {
            return Err("invalid USB input or queue full");
        }
        if self.keyboard && data.len() != 8 {
            return Err("expected an eight-byte boot report");
        }
        self.input
            .push_back(Packet::new(data).ok_or("USB packet exceeds 64 bytes")?);
        Ok(())
    }
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }
    fn valid_token(&self, t: Token) -> bool {
        t.address < 128
            && t.ep < 16
            && match t.kind {
                Kind::Setup(pid, _) => t.ep == 0 && pid == Pid::Data0,
                Kind::Out(_, p) => p.valid() && (!self.keyboard || p.bytes().len() <= 8),
                _ => true,
            }
    }
    fn is_cdc(&self) -> bool {
        !self.stream && !self.keyboard && self.ports.is_empty() && self.disk.is_none()
    }
    fn mps(&self) -> usize {
        if self.high { 64 } else { 8 }
    }
    fn request(&mut self, s: [u8; 8]) {
        self.setup = Some(s);
        self.control = Pid::Data1;
        self.reply = match s {
            [128, 6, 0, 1, ..] => vec![
                18,
                1,
                0,
                2,
                if !self.ports.is_empty() {
                    9
                } else if self.is_cdc() {
                    2
                } else {
                    0
                },
                0,
                if self.high { 2 } else { 0 },
                self.mps() as u8,
                0xfe,
                0xca,
                1,
                0,
                0,
                1,
                0,
                0,
                0,
                1,
            ],
            [128, 6, 0, 2, ..] if self.disk.is_some() => storage::CONFIG.to_vec(),
            [128, 6, 0, 2, ..] if !self.ports.is_empty() => hub::CONFIG.to_vec(),
            [161, 254, 0, 0, 0, 0, 1, 0] if self.disk.is_some() => vec![0],
            [2, 1, 0, 0, 2 | 130, 0, 0, 0] if self.disk.is_some() => vec![],
            [33, 255, 0, 0, 0, 0, 0, 0] if self.disk.is_some() => vec![],
            [160 | 163 | 35, ..] if !self.ports.is_empty() => match self.hub_request(s) {
                Some(b) => b,
                None => {
                    self.setup = None;
                    vec![]
                }
            },
            [161, 1, ..] if self.keyboard => self.report.to_vec(),
            [161, 2, ..] if self.keyboard => vec![self.idle],
            [161, 3, ..] if self.keyboard => vec![self.protocol],
            [0, 1 | 3, 1, 0, 0, 0, 0, 0] => vec![],
            [128, 0, ..] => vec![2 * u8::from(self.wake), 0],
            [128, 6, 0, 2, ..] if self.stream => vec![
                9, 2, 32, 0, 1, 1, 0, 128, 25, 9, 4, 0, 0, 2, 255, 0, 0, 0, 7, 5, 2, 1, 64, 0, 1,
                7, 5, 130, 1, 64, 0, 1,
            ],
            [128, 6, 0, 2, ..] => if self.keyboard { HID } else { CDC }.to_vec(),
            [129, 6, 0, 34, ..] if self.keyboard => REPORT.to_vec(),
            [129, 6, 0, 33, ..] if self.keyboard => HID[18..27].to_vec(),
            [128, 8, ..] => vec![self.configured as u8],
            [129..=130, 0, ..] => vec![0, 0],
            [0, 5, 0..=127, 0, 0, 0, 0, 0] | [0, 9, 0..=1, 0, 0, 0, 0, 0] => vec![],
            [33, 10, ..] | [33, 11, 0..=1, ..] if self.keyboard => vec![],
            [33, 32 | 34, ..] if self.is_cdc() => vec![],
            [161, 33, ..] if self.is_cdc() => self.line.to_vec(),
            _ => {
                self.setup = None;
                vec![]
            }
        };
        self.reply
            .truncate(u16::from_le_bytes([s[6], s[7]]) as usize);
    }
}
impl UsbDevicePort for Peer {
    fn speed(&self) -> Speed {
        if self.keyboard {
            Speed::Low
        } else if self.high {
            Speed::High
        } else {
            Speed::Full
        }
    }
    fn route(&mut self, r: Route) -> Option<&mut dyn UsbDevicePort> {
        match r {
            Route::Root => Some(self),
            Route::Hub { address, port } if address == self.address && self.configured => {
                let p = self.port(port)?;
                p.active().then_some(&mut p.child as &mut dyn UsbDevicePort)
            }
            _ => None,
        }
    }
    fn next_event(&self) -> Option<u64> {
        self.ports.iter().filter_map(hub::Port::due).min()
    }
    fn service(&mut self, at: u64) {
        for p in &mut self.ports {
            p.service(at)
        }
    }
    fn remote_wake(&self) -> bool {
        self.suspended && self.wake && !self.input.is_empty()
    }
    fn valid_port(&self) -> bool {
        self.address < 128
            && (!self.repeat || self.keyboard)
            && self.protocol <= 1
            && self.reply.len() <= 67
            && self.input.len() <= 64
            && self.output.len() <= 4096
            && self.frame.is_none_or(|f| f < 2048)
            && self
                .input
                .iter()
                .all(|p| p.valid() && (!self.keyboard || p.bytes().len() == 8))
            && self
                .pending
                .is_none_or(|t| self.valid_token(t) && t.address == self.address)
            && self.disk.as_ref().is_none_or(|d| d.valid())
            && self.ports.len() <= 7
            && self.ports.iter().all(hub::Port::valid)
            && (!self.high || !self.ports.is_empty())
            && [
                self.keyboard,
                self.stream,
                self.disk.is_some(),
                !self.ports.is_empty(),
            ]
            .into_iter()
            .filter(|v| *v)
            .count()
                <= 1
    }
    fn iso(&mut self, _at: u64, address: u8, endpoint: u8, data: &mut [u8]) -> Option<usize> {
        if self.suspended || !self.stream || !self.configured || address != self.address {
            return None;
        }
        match endpoint {
            0x82 => {
                let packet = self.input.front()?;
                let bytes = packet.bytes();
                data.get_mut(..bytes.len())?.copy_from_slice(bytes);
                let n = bytes.len();
                self.input.pop_front();
                Some(n)
            }
            2 if data.len() <= 64 && self.output.len() + data.len() <= 4096 => {
                self.output.extend_from_slice(data);
                Some(data.len())
            }
            _ => None,
        }
    }
    fn pull_up(&self) -> bool {
        true
    }
    fn bus_reset(&mut self, _: u64) {
        let mut fresh = if self.keyboard {
            Self::keyboard()
        } else {
            Self::cdc()
        };
        fresh.stream = self.stream;
        fresh.high = self.high;
        fresh.disk = self.disk.take();
        if let Some(d) = &mut fresh.disk {
            d.reset()
        }
        fresh.ports = std::mem::take(&mut self.ports);
        for p in &mut fresh.ports {
            p.clear()
        }
        fresh.input = std::mem::take(&mut self.input);
        fresh.output = std::mem::take(&mut self.output);
        *self = fresh;
    }
    fn sof(&mut self, _at: u64, frame: u16) {
        for p in &mut self.ports {
            if p.active() && !p.child.keyboard {
                p.child.sof(_at, frame)
            }
        }
        self.frame = Some(frame);
    }
    fn suspend(&mut self, _: u64) {
        self.suspended = true
    }
    fn resume(&mut self, _: u64) {
        self.suspended = false
    }
    fn token(&mut self, at: u64, t: Token) -> Answer {
        self.pending = None;
        if self.suspended || self.address != t.address || !self.valid_token(t) {
            return Answer::Silent;
        }
        let answer = match (t.ep, t.kind) {
            (0, Kind::Setup(Pid::Data0, _)) => Answer::Ack,
            (0, _) if self.setup.is_none() => Answer::Stall,
            (0, Kind::In) => Answer::Data(
                self.control,
                Packet::new(&self.reply[..self.mps().min(self.reply.len())]).unwrap(),
            ),
            (0, Kind::Out(Pid::Data1, p))
                if p.bytes().is_empty()
                    || matches!(self.setup, Some([33, 32, ..])) && p.bytes().len() == 7 =>
            {
                Answer::Ack
            }
            (_, _) if self.stream => Answer::Silent,
            (_, _) if !self.configured => Answer::Stall,
            (1, Kind::In) if !self.ports.is_empty() => self.interrupt(),
            (_, _) if !self.ports.is_empty() => Answer::Stall,
            (2, Kind::In) if self.disk.as_ref().is_some_and(|d| d.halted(130)) => Answer::Stall,
            (2, Kind::Out(..)) if self.disk.as_ref().is_some_and(|d| d.halted(2)) => Answer::Stall,
            (2, Kind::In) if self.disk.is_some() => self
                .disk
                .as_ref()
                .and_then(|d| d.input())
                .map_or(Answer::Nak, |p| Answer::Data(self.tx, p)),
            (2, Kind::Out(pid, p)) if self.disk.is_some() => {
                if pid != self.rx || self.disk.as_mut().unwrap().check_out(p.bytes()) {
                    Answer::Ack
                } else {
                    Answer::Stall
                }
            }
            (1, Kind::In)
                if self.keyboard
                    && (self.repeat
                        || self.input.is_empty()
                            && self.idle != 0
                            && at.saturating_sub(self.last_report)
                                >= u64::from(self.idle) * 48000) =>
            {
                self.repeat = true;
                Answer::Data(self.tx, Packet::new(&self.report).unwrap())
            }
            (1, Kind::In) if !self.keyboard => Answer::Nak,
            (ep, Kind::In) if ep == if self.keyboard { 1 } else { 2 } => self
                .input
                .front()
                .map_or(Answer::Nak, |p| Answer::Data(self.tx, *p)),
            (2, Kind::Out(pid, p)) if !self.keyboard => {
                if pid == self.rx && self.output.len() + p.bytes().len() > 4096 {
                    Answer::Nak
                } else {
                    Answer::Ack
                }
            }
            _ => Answer::Stall,
        };
        if matches!(answer, Answer::Data(..) | Answer::Ack) {
            self.pending = Some(t);
        }
        answer
    }
    fn handshake(&mut self, at: u64, ack: bool) {
        let Some(t) = self.pending.take() else {
            return;
        };
        match (t.ep, t.kind) {
            (_, Kind::In) if !ack => (),
            (0, Kind::Setup(_, s)) => self.request(s),
            (0, Kind::In) if self.setup.is_some_and(|s| s[0] & 128 != 0) => {
                self.reply.drain(..self.mps().min(self.reply.len()));
                self.control = self.control.toggle();
            }
            (0, Kind::Out(_, p)) if p.bytes().len() == 7 => self.line.copy_from_slice(p.bytes()),
            (0, _) => match self.setup.take() {
                Some([0, r @ (1 | 3), 1, ..]) => self.wake = r == 3,
                Some([33, 10, _, v, ..]) => {
                    self.idle = v;
                    self.last_report = at
                }
                Some([33, 11, v, ..]) => self.protocol = v,
                Some([33, 34, v, ..]) => self.lines = v,
                Some([33, 255, ..]) => {
                    if let Some(d) = &mut self.disk {
                        d.bulk_reset()
                    }
                }
                Some([2, 1, 0, 0, ep, ..]) => {
                    if let Some(d) = &mut self.disk {
                        d.clear_halt(ep);
                        if ep == 2 {
                            self.rx = Pid::Data0
                        } else {
                            self.tx = Pid::Data0
                        }
                    }
                }
                Some([35, r, f, _, n, ..]) => {
                    if let Some(p) = self.port(n) {
                        p.feature(at, r == 3, f)
                    }
                }
                Some([0, 5, a, ..]) => self.address = a,
                Some([0, 9, c, ..]) => {
                    self.configured = c != 0;
                    self.tx = Pid::Data0;
                    self.rx = Pid::Data0;
                }
                _ => (),
            },
            (_, Kind::In) => {
                if self.keyboard {
                    self.last_report = at
                }
                if let Some(d) = &mut self.disk {
                    d.ack()
                } else if !std::mem::take(&mut self.repeat)
                    && let Some(p) = self.input.pop_front()
                    && self.keyboard
                {
                    self.report.copy_from_slice(p.bytes())
                }
                self.tx = self.tx.toggle();
            }
            (_, Kind::Out(pid, p)) if pid == self.rx => {
                if let Some(d) = &mut self.disk {
                    d.out(p.bytes())
                } else {
                    self.output.extend(p.bytes())
                }
                self.rx = self.rx.toggle();
            }
            _ => (),
        }
    }
}
#[derive(Debug, Serialize)]
pub struct PeerState {
    pub device: &'static str,
    pub address: u8,
    pub configured: bool,
    pub pending: usize,
    pub output: Vec<u8>,
    pub ports: Vec<PeerState>,
}
impl Peer {
    pub fn state(&self) -> PeerState {
        PeerState {
            device: if self.keyboard {
                "keyboard"
            } else if self.disk.is_some() {
                "storage"
            } else if self.stream {
                "iso"
            } else if !self.ports.is_empty() {
                "hub"
            } else {
                "cdc"
            },
            address: self.address,
            configured: self.configured,
            pending: self.input.len(),
            output: self.output.clone(),
            ports: self.ports.iter().map(|p| p.child.state()).collect(),
        }
    }
    pub fn inject(&mut self, spec: &str, bytes: &[u8]) -> Result<(), &'static str> {
        let mut fields = spec.split(':');
        let action = fields.next().unwrap();
        let port = fields
            .next()
            .unwrap_or("0")
            .parse::<u8>()
            .map_err(|_| "invalid USB port")?;
        let lba = fields.next();
        if fields.next().is_some() {
            return Err("invalid USB input");
        }
        if matches!(action, "connect" | "disconnect") && bytes.is_empty() && lba.is_none() {
            return self.connect_port(port, action == "connect");
        }
        let d = if port == 0 {
            self
        } else {
            self.child(port).ok_or("invalid USB port")?
        };
        match (action, lba) {
            ("input", None) => d.enqueue(bytes),
            ("sector", Some(i)) => {
                d.write_sector(i.parse().map_err(|_| "invalid USB sector")?, bytes)
            }
            ("drain", None) if bytes.is_empty() => {
                d.take_output();
                Ok(())
            }
            _ => Err("invalid USB peer input"),
        }
    }
}
impl std::str::FromStr for Peer {
    type Err = &'static str;
    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        fn device(s: &str) -> Result<Peer, &'static str> {
            match s {
                "cdc" => Ok(Peer::cdc()),
                "keyboard" => Ok(Peer::keyboard()),
                "iso" => Ok(Peer::isochronous()),
                "storage" => Peer::storage(2048),
                _ => Err("expected USB keyboard, cdc, storage or iso"),
            }
        }
        if let Some(children) = spec.strip_prefix("hub:") {
            if children.len() > 64 {
                return Err("invalid USB hub");
            }
            Self::hub(
                Speed::Full,
                children.split(',').map(device).collect::<Result<_, _>>()?,
            )
        } else {
            device(spec)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    // USB 2.0 §§8.5, 9.4 and CH32X035 RM §18.2.3. Retry IN until ACK.
    #[test]
    fn control_and_bulk_retry() {
        let mut d = Peer::cdc();
        let mut t = Token {
            address: 0,
            ep: 0,
            kind: Kind::Setup(Pid::Data0, [0, 9, 1, 0, 0, 0, 0, 0]),
        };
        assert_eq!(d.token(0, t), Answer::Ack);
        d.handshake(1, true);
        t.kind = Kind::In;
        assert_eq!(d.token(2, t), Answer::Data(Pid::Data1, Packet::default()));
        d.handshake(3, true);
        t.ep = 2;
        let packet = Packet::new(b"abc").unwrap();
        d.enqueue(b"abc").unwrap();
        for ack in [false, true] {
            assert_eq!(d.token(4, t), Answer::Data(Pid::Data0, packet));
            d.handshake(5, ack);
        }
        assert_eq!(d.token(6, t), Answer::Nak);
        t.kind = Kind::Out(Pid::Data0, packet);
        for _ in 0..2 {
            assert_eq!(d.token(7, t), Answer::Ack);
            d.handshake(8, true);
        }
        assert_eq!(d.take_output(), b"abc");
    }
}
