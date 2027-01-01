//! Single-port fixtures for firmware-driven hosts. EP0 uses eight-byte packets at both speeds.
use crate::usb::{Answer, Kind, Packet, Pid, Token, UsbDevicePort};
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
    128,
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
    fn request(&mut self, s: [u8; 8]) {
        self.setup = Some(s);
        self.control = Pid::Data1;
        self.reply = match s {
            [128, 6, 0, 1, ..] => vec![
                18,
                1,
                0,
                2,
                if self.keyboard || self.stream { 0 } else { 2 },
                0,
                0,
                8,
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
            [128, 6, 0, 2, ..] if self.stream => vec![
                9, 2, 32, 0, 1, 1, 0, 128, 25, 9, 4, 0, 0, 2, 255, 0, 0, 0, 7, 5, 2, 1, 64, 0, 1,
                7, 5, 130, 1, 64, 0, 1,
            ],
            [128, 6, 0, 2, ..] => if self.keyboard { HID } else { CDC }.to_vec(),
            [129, 6, 0, 34, ..] if self.keyboard => REPORT.to_vec(),
            [129, 6, 0, 33, ..] if self.keyboard => HID[18..27].to_vec(),
            [128, 8, ..] => vec![self.configured as u8],
            [128..=130, 0, ..] => vec![0, 0],
            [0, 5, 0..=127, 0, 0, 0, 0, 0] | [0, 9, 0..=1, 0, 0, 0, 0, 0] => vec![],
            [33, 10 | 11, ..] if self.keyboard => vec![],
            [33, 32 | 34, ..] if !self.keyboard && !self.stream => vec![],
            [161, 33, ..] if !self.keyboard && !self.stream => self.line.to_vec(),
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
    fn iso(&mut self, _at: u64, address: u8, endpoint: u8, data: &mut [u8]) -> Option<usize> {
        if !self.stream || !self.configured || address != self.address {
            return None;
        }
        match endpoint {
            0x82 => {
                let packet = self.input.pop_front()?;
                let bytes = packet.bytes();
                data.get_mut(..bytes.len())?.copy_from_slice(bytes);
                Some(bytes.len())
            }
            2 if data.len() <= 64 => {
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
        fresh.input = std::mem::take(&mut self.input);
        fresh.output = std::mem::take(&mut self.output);
        *self = fresh;
    }
    fn sof(&mut self, _: u64, frame: u16) {
        self.frame = Some(frame);
    }
    fn suspend(&mut self, _: u64) {}
    fn resume(&mut self, _: u64) {}
    fn token(&mut self, _: u64, t: Token) -> Answer {
        self.pending = None;
        if self.address != t.address {
            return Answer::Silent;
        }
        let answer = match (t.ep, t.kind) {
            (0, Kind::Setup(Pid::Data0, _)) => Answer::Ack,
            (0, _) if self.setup.is_none() => Answer::Stall,
            (0, Kind::In) => Answer::Data(
                self.control,
                Packet::new(&self.reply[..8.min(self.reply.len())]).unwrap(),
            ),
            (0, Kind::Out(Pid::Data1, p))
                if p.bytes().is_empty()
                    || matches!(self.setup, Some([33, 32, ..])) && p.bytes().len() == 7 =>
            {
                Answer::Ack
            }
            (_, _) if self.stream => Answer::Silent,
            (_, _) if !self.configured => Answer::Stall,
            (1, Kind::In) if !self.keyboard => Answer::Nak,
            (ep, Kind::In) if ep == if self.keyboard { 1 } else { 2 } => self
                .input
                .front()
                .map_or(Answer::Nak, |p| Answer::Data(self.tx, *p)),
            (2, Kind::Out(..)) if !self.keyboard => Answer::Ack,
            _ => Answer::Stall,
        };
        if matches!(answer, Answer::Data(..) | Answer::Ack) {
            self.pending = Some(t);
        }
        answer
    }
    fn handshake(&mut self, _: u64, ack: bool) {
        let Some(t) = self.pending.take() else {
            return;
        };
        match (t.ep, t.kind) {
            (_, Kind::In) if !ack => (),
            (0, Kind::Setup(_, s)) => self.request(s),
            (0, Kind::In) if self.setup.is_some_and(|s| s[0] & 128 != 0) => {
                self.reply.drain(..8.min(self.reply.len()));
                self.control = self.control.toggle();
            }
            (0, Kind::Out(_, p)) if p.bytes().len() == 7 => self.line.copy_from_slice(p.bytes()),
            (0, _) => match self.setup.take() {
                Some([0, 5, a, ..]) => self.address = a,
                Some([0, 9, c, ..]) => {
                    self.configured = c != 0;
                    self.tx = Pid::Data0;
                    self.rx = Pid::Data0;
                }
                _ => (),
            },
            (_, Kind::In) => {
                self.input.pop_front();
                self.tx = self.tx.toggle();
            }
            (_, Kind::Out(pid, p)) if pid == self.rx => {
                self.output.extend(p.bytes());
                self.rx = self.rx.toggle();
            }
            _ => (),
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
