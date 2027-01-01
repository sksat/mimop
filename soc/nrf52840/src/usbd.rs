//! EasyDMA and bus ownership are separate. END releases RAM, EPDATA releases the endpoint.
use crate::{bus::RAM, ip::Events};
use mimop::usb::{Answer, Kind, Packet, Pid, Token, UsbDevicePort};
use serde::{Deserialize, Serialize};

const SETUP: u32 = 1 << 23;
const ENDOUT0: u32 = 1 << 12;
const DONE: u32 = 1 << 10;
const DATA: u32 = 1 << 24;
const EVENT: u32 = 1 << 22;
const READY: u32 = 1 << 11;
const SUPPORTED: u32 = 0x1ffffff;

pub fn endpoint(o: u32, task: bool) -> bool {
    if task {
        matches!(o, 4..=0x5c)
    } else {
        (0x100..=0x160).contains(&o) && SUPPORTED & (1 << ((o - 0x100) / 4)) != 0
    }
}

#[derive(Default, Copy, Clone, Serialize, Deserialize)]
struct Endpoint {
    ptr: u32,
    max: u32,
    amount: u32,
    packet: Option<Packet>,
    pid: Pid,
    stall: bool,
    armed: bool,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Device {
    pub events: Events,
    // Each pulse reaches PPI before the next instruction, even if EVENTS is still set.
    #[serde(skip)]
    pub pulses: u32,
    pub powered: bool,
    pub suspended: Option<u64>,
    pub low: bool,
    dpdm: u32,
    driven: u32,
    earliest: u64,
    duration: u64,
    pub line_due: Option<u64>,
    enabled: bool,
    pullup: bool,
    cause: u32,
    shorts: u32,
    started: u32,
    data: u32,
    frame: u16,
    address: u8,
    setup: [u8; 8],
    status: bool,
    mask: [u32; 2],
    ep: [[Endpoint; 9]; 2],
    split: u32,
    zero: bool,
    iso: [Option<Vec<u8>>; 2],
    crc_error: bool,
    received: bool,
    crossed_sof: bool,
    iso_size: Option<u32>,
    pending: Option<Token>,
    unlocked: bool,
    workaround: [bool; 2],
    pub dma_due: Option<u64>,
    dma: (usize, usize),
}
impl Device {
    pub fn cancel_drive(&mut self) {
        self.line_due = None;
        self.driven = 0;
    }
    pub fn advance_line(&mut self, now: u64) {
        if self.line_due == Some(now) {
            if self.driven == 1 {
                self.driven = 4;
                self.line_due = Some(now.saturating_add(self.duration))
            } else {
                self.cancel_drive()
            }
        }
    }
    fn wakeup(&self) -> bool {
        self.powered && self.driven == 4
    }
    pub fn valid(&self) -> bool {
        self.shorts & !31 == 0
            && self.mask.iter().all(|&m| m <= 511)
            && self.ep.iter().all(|row| {
                row.iter().enumerate().all(|(i, e)| {
                    let limit = if i == 8 { 1023 } else { 64 };
                    e.max <= limit && e.amount <= limit && e.packet.is_none_or(|p| p.valid())
                })
            })
            && self
                .iso
                .iter()
                .flatten()
                .all(|v| v.len() <= self.capacity())
            && matches!(self.split, 0 | 128)
            && self.pending.is_none_or(|t| t.ep < 8)
            && self.dma_due.is_none_or(|_| {
                self.dma.0 < 2
                    && self.dma.1 < 9
                    && Self::range(&self.ep[self.dma.0][self.dma.1]).is_some()
            })
    }
    pub fn magic(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match (o, w) {
            (0xc00, None) => return Some(if self.unlocked { 0x9375 } else { 0 }),
            (0xc00, Some(0x9375)) => self.unlocked = !self.unlocked,
            (0xc14, Some(v @ (0 | 0xc0))) if self.unlocked => self.workaround[0] = v != 0,
            (0xd14, Some(v @ (0 | 3))) if self.unlocked => self.workaround[1] = v != 0,
            _ => return None,
        }
        Some(0)
    }
    fn raise(&mut self, flags: u32) {
        self.events.flags |= flags;
        self.pulses |= flags;
    }
    pub fn apply_shortcuts(&mut self, now: u64) -> Result<(), &'static str> {
        if self.crossed_sof {
            return Err("ISO DMA crossed SOF");
        }
        if self.shorts == 0 {
            return Ok(());
        }
        for (bit, (event, task, name)) in [
            (DONE, 4, "STARTEPIN0"),
            (DONE, 0x28, "STARTEPOUT0"),
            (DONE, 0x50, "EP0STATUS"),
            (ENDOUT0, 0x50, "EP0STATUS"),
            (ENDOUT0, 0x4c, "EP0RCVOUT"),
        ]
        .into_iter()
        .enumerate()
        {
            if self.pulses & event != 0 && self.shorts & (1 << bit) != 0 {
                self.access(now, task, Some(1)).ok_or(name)?;
            }
        }
        Ok(())
    }
    fn signal(&mut self, cause: u32) {
        self.cause |= cause;
        self.raise(EVENT);
    }
    fn range(e: &Endpoint) -> Option<std::ops::Range<usize>> {
        if e.max == 0 {
            return Some(0..0);
        }
        let start = e.ptr.checked_sub(RAM)? as usize;
        let end = start.checked_add(e.max as usize)?;
        (end <= crate::bus::SIZE as usize).then_some(start..end)
    }
    fn capacity(&self) -> usize {
        if self.split == 0 { 1023 } else { 512 }
    }
    fn iso_in(&mut self) -> Option<Vec<u8>> {
        if self.mask[0] & 256 == 0 {
            return None;
        }
        self.iso[0].take().or_else(|| self.zero.then(Vec::new))
    }
    fn iso_out(&mut self, data: &[u8], crc_ok: bool) -> Result<(), String> {
        if self.mask[1] & 256 == 0 {
            return Ok(());
        }
        if data.len() > self.capacity() || self.dma_due.is_some() && self.dma == (1, 8) {
            return Err("ISO OUT buffer capacity or DMA conflict".into());
        }
        self.iso_size = Some(if data.is_empty() {
            1 << 16
        } else {
            data.len() as u32
        });
        self.iso[1] = Some(data.to_vec());
        self.received = true;
        self.crc_error = !crc_ok;
        Ok(())
    }
    fn start(&mut self, now: u64, d: usize, i: usize) -> Option<u32> {
        let e = &self.ep[d][i];
        if !self.enabled
            || self.mask[d] & (1 << i) == 0
            || self.dma_due.is_some()
            || if i == 8 {
                if d == 0 {
                    e.max as usize > self.capacity() || self.iso[0].is_some()
                } else {
                    self.iso[1].as_ref()?.len() > e.max as usize
                }
            } else if d == 0 {
                e.packet.is_some()
            } else {
                e.packet?.bytes().len() != e.max as usize
            }
        {
            return None;
        }
        Self::range(e)?;
        self.dma = (d, i);
        self.dma_due = Some(now.saturating_add(1 + u64::from(e.max)));
        self.started |= 1 << (16 * d + i);
        self.raise(2);
        Some(0)
    }
    pub(crate) fn complete(&mut self, ram: &mut crate::bus::power::Dma<'_>) -> Option<()> {
        self.dma_due = None;
        let (d, i) = self.dma;
        let e = self.ep.get_mut(d)?.get_mut(i)?;
        let bytes = ram.get_mut(Self::range(e)?)?;
        if i == 8 {
            e.amount = if d == 0 {
                self.iso[0] = Some(bytes.to_vec());
                e.max
            } else {
                let data = self.iso[1].take()?;
                bytes.get_mut(..data.len())?.copy_from_slice(&data);
                data.len() as u32
            };
            self.raise(if d == 0 { 1 << 11 } else { 1 << 20 });
            return Some(());
        }
        if d == 0 {
            e.packet = Some(Packet::new(bytes)?);
        } else {
            let p = e.packet.take()?;
            if p.bytes().len() != bytes.len() {
                return None;
            }
            bytes.copy_from_slice(p.bytes());
        }
        e.amount = e.max;
        self.raise(1 << (2 + 10 * d + i));
        Some(())
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        if self.low && matches!(o,4..=0x5c|0x420..=0x460|0x470..=0x4c0|0x504|0x50c..=0x520) {
            return None;
        }
        let v = w.unwrap_or_default();
        if w.is_none() {
            return Some(match o {
                0x100..=0x160 | 0x304 | 0x308 => {
                    return self
                        .events
                        .access(o, o.checked_sub(0x100).map(|n| n / 4), None);
                }
                0x200 => self.shorts,
                0x300 => self.events.enabled,
                0x400 => self.cause,
                0x420..=0x43c => self.ep[0][((o - 0x420) / 4) as usize].stall.into(),
                0x444..=0x460 => self.ep[1][((o - 0x444) / 4) as usize].stall.into(),
                0x468 => self.started,
                0x46c => self.data,
                0x470 => self.address.into(),
                0x480..=0x49c => self.setup[((o - 0x480) / 4) as usize].into(),
                0x4a0..=0x4bc => self.ep[1][((o - 0x4a0) / 4) as usize]
                    .packet
                    .map_or(0, |p| p.bytes().len() as u32),
                0x4c0 => self.iso_size.unwrap_or(1 << 16),
                0x51c => self.split,
                0x530 => self.zero.into(),
                0x500 => self.enabled.into(),
                0x504 => self.pullup.into(),
                0x510 => self.mask[0],
                0x514 => self.mask[1],
                0x520 => self.frame.into(),
                0x52c => self.low.into(),
                0x508 => self.dpdm,
                0x600..=0x7a8 => return self.descriptor(o, w),
                _ => return None,
            });
        }
        match o {
            4..=0x24 if v == 1 => return self.start(now, 0, ((o - 4) / 4) as usize),
            0x28..=0x48 if v == 1 => return self.start(now, 1, ((o - 0x28) / 4) as usize),
            0x4c if v == 1 => self.ep[1][0].armed = true,
            0x50 if v == 1 => self.status = true,
            0x54 if v <= 1 => {
                for ep in &mut self.ep {
                    ep[0].stall = v != 0
                }
            }
            0x100..=0x160 if v <= 1 => return self.events.access(o, Some((o - 0x100) / 4), w),
            0x200 if v & !31 == 0 => self.shorts = v,
            0x300 if v & !SUPPORTED == 0 => self.events.enabled = v,
            0x304 if v & !SUPPORTED == 0 => self.events.enabled |= v,
            0x308 => self.events.enabled &= !v,
            0x400 => self.cause &= !v,
            0x468 => self.started &= !v,
            0x46c => self.data &= !v,
            0x4a0..=0x4bc if v == 0 => {
                let e = &mut self.ep[1][((o - 0x4a0) / 4) as usize];
                if e.packet.is_some() {
                    return None;
                }
                e.armed = o != 0x4a0;
            }
            0x500 if v == 1 => {
                self.enabled = true;
                self.signal(READY)
            }
            0x500 if v == 0 => {
                *self = Self {
                    powered: self.powered,
                    ..Default::default()
                }
            }
            0x52c if v == 1 && self.enabled && self.suspended.is_some() => self.low = true,
            0x52c if v == 0 => {
                self.low = false;
                if self.enabled {
                    self.signal(1024)
                }
            }
            0x508 if matches!(v, 0 | 1 | 2 | 4) => self.dpdm = v,
            0x58 if v == 1 && self.powered && self.enabled && self.dpdm != 0 => {
                self.cancel_drive();
                if self.dpdm == 1 {
                    if self.suspended.is_none() || self.duration == 0 {
                        return None;
                    }
                    self.driven = 1;
                    self.line_due = Some(self.earliest.max(now));
                    self.advance_line(now);
                } else {
                    self.driven = self.dpdm
                }
            }
            0x5c if v == 1 => self.cancel_drive(),
            0x504 if v <= 1 => self.pullup = v != 0,
            0x530 if v <= 1 => self.zero = v == 1,
            0x51c
                if matches!(v, 0 | 128)
                    && self.dma_due.is_none()
                    && self.iso.iter().all(Option::is_none)
                    && (v != 0 || self.mask[0] & self.mask[1] & 256 == 0) =>
            {
                self.split = v
            }
            0x510 | 0x514 if v <= 511 => {
                let d = ((o - 0x510) / 4) as usize;
                if self.split == 0 && self.mask[d ^ 1] & v & 256 != 0 {
                    return None;
                }
                if self.dma_due.is_some() && self.dma.0 == d && v & (1 << self.dma.1) == 0 {
                    return None;
                }
                if v & 256 == 0 {
                    self.iso[d] = None
                }
                for (i, ep) in self.ep[d].iter_mut().enumerate() {
                    if v & (1 << i) == 0 {
                        *ep = Endpoint::default();
                    }
                }
                self.mask[d] = v;
            }
            0x518 | 0x50c if v & !0x387 == 0 => {
                let e = &mut self.ep[usize::from(v & 128 == 0)][(v & 7) as usize];
                match (o, v >> 8) {
                    (0x518, 0 | 1) => {
                        e.stall = v & 256 != 0;
                        if !e.stall {
                            e.pid = Pid::Data0
                        }
                    }
                    (0x50c, 1) => e.pid = Pid::Data0,
                    (0x50c, 2) => e.pid = Pid::Data1,
                    _ => return None,
                }
            }
            0x600..=0x7a8 => return self.descriptor(o, w),
            _ => return None,
        }
        Some(0)
    }
    fn descriptor(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        let d = usize::from(o >= 0x700);
        let i = (o as usize & 255) / 20;
        if w.is_some() && self.dma_due.is_some() && self.dma == (d, i) {
            return None;
        }
        let e = self.ep[d].get_mut(i)?;
        let reg = match (o & 255) % 20 {
            0 => &mut e.ptr,
            4 if w.unwrap_or(0) <= if i == 8 { 1023 } else { 64 } => &mut e.max,
            8 if w.is_none() => &mut e.amount,
            _ => return None,
        };
        if let Some(v) = w {
            *reg = v
        }
        Some(*reg)
    }
}
impl UsbDevicePort for Device {
    fn pull_up(&self) -> bool {
        self.powered && self.enabled && self.pullup
    }
    fn bus_reset(&mut self, _: u64) {
        self.cancel_drive();
        self.suspended = None;
        self.low = false;
        self.ep = Default::default();
        self.iso = Default::default();
        self.iso_size = None;
        self.received = false;
        self.crossed_sof = false;
        self.crc_error = false;
        self.mask = [1; 2];
        self.address = 0;
        self.pending = None;
        self.status = false;
        self.dma_due = None;
        self.data = 0;
        self.started = 0;
        self.events.flags = 0;
        self.raise(1);
    }
    fn sof(&mut self, _: u64, frame: u16) {
        self.frame = frame;
        if std::mem::take(&mut self.crc_error) {
            self.signal(1)
        }
        if self.dma_due.is_some() && self.dma.1 == 8 {
            self.crossed_sof = true
        }
        if !std::mem::take(&mut self.received) {
            self.iso[1] = None;
            self.iso_size = Some(0)
        }
        self.raise(1 << 21)
    }
    fn suspend(&mut self, at: u64) {
        self.suspended = Some(at);
        self.signal(1 << 8)
    }
    fn resume(&mut self, _: u64) {
        self.suspended = None;
        if self.driven == 1 {
            self.cancel_drive()
        }
        self.signal(1 << 9)
    }
    fn token(&mut self, _: u64, t: Token) -> Answer {
        let i = t.ep as usize;

        if self.low
            || self.suspended.is_some()
            || self.driven != 0
            || t.address != self.address
            || i >= 8
        {
            return Answer::Silent;
        }
        let d = usize::from(!matches!(t.kind, Kind::In));
        let e = &self.ep[d][i];
        let a = match t.kind {
            Kind::Setup(Pid::Data0, _) if i == 0 => Answer::Ack,
            _ if e.stall => Answer::Stall,
            _ if self.mask[d] & (1 << i) == 0 => Answer::Nak,
            Kind::In if i == 0 && self.status && self.setup[0] & 128 == 0 => {
                Answer::Data(Pid::Data1, Packet::default())
            }
            Kind::Out(Pid::Data1, p)
                if i == 0 && self.status && self.setup[0] & 128 != 0 && p.bytes().is_empty() =>
            {
                Answer::Ack
            }
            Kind::In => e.packet.map_or(Answer::Nak, |p| Answer::Data(e.pid, p)),
            Kind::Out(pid, _) if pid != e.pid => return Answer::Ack,
            Kind::Out(..) if e.armed && e.packet.is_none() => Answer::Ack,
            _ => Answer::Nak,
        };
        if matches!(a, Answer::Ack | Answer::Data(..)) {
            self.pending = Some(t)
        }
        a
    }
    fn handshake(&mut self, _: u64, ack: bool) {
        let Some(t) = self.pending.take() else { return };
        let i = t.ep as usize;
        if i >= 8 {
            return;
        }
        if let Kind::Setup(_, s) = t.kind {
            self.setup = s;
            for ep in &mut self.ep {
                ep[0] = Endpoint {
                    pid: Pid::Data1,
                    ..Default::default()
                }
            }
            if self.dma.1 == 0 {
                self.dma_due = None
            }
            self.events.flags &= !DONE;
            self.raise(SETUP);
            self.status = s[..2] == [0, 5];
            return;
        }
        if !ack && t.kind == Kind::In {
            return;
        }
        if i == 0 && self.status {
            if self.setup[..2] == [0, 5] {
                self.address = self.setup[2] & 127
            }
            self.status = false;
            return;
        }
        let d = usize::from(t.kind != Kind::In);
        let e = &mut self.ep[d][i];
        e.pid = e.pid.toggle();
        e.armed = false;
        e.packet = if let Kind::Out(_, p) = t.kind {
            Some(p)
        } else {
            None
        };
        if i == 0 {
            self.raise(DONE);
        } else {
            self.data |= 1 << (16 * d + i);
            self.raise(DATA);
        }
    }
}

impl crate::System {
    /// Notify the device at suspend detection. Supply the remaining idle interval
    /// and the hardware K pulse duration in 64 MHz ticks.
    pub fn usb_suspend(&mut self, wait: u64, duration: u64) -> Result<(), String> {
        self.sync();
        let now = self.tick.0;
        let d = &mut self.bus.usb.device;
        if !d.pull_up() || d.suspended.is_some() || d.pending.is_some() || duration == 0 {
            return Err(
                "USB suspend requires an idle connected device and a nonzero K duration".into(),
            );
        }
        d.earliest = now.saturating_add(wait);
        d.duration = duration;
        d.suspend(now);
        self.bus.usb_event();
        self.sync();
        Ok(())
    }
    pub fn usb_wakeup_asserted(&self) -> bool {
        self.bus.usb.device.wakeup()
    }
    /// Deliver the host's resume signalling independently of the device wake request.
    pub fn usb_resume(&mut self) -> Result<(), String> {
        self.sync();
        let now = self.tick.0;
        let link = &mut self.bus.usb;
        let since = link.device.suspended.ok_or("USB bus is not suspended")?;
        link.pause_for(now.saturating_sub(since));
        link.device.resume(now);
        self.bus.usb_event();
        self.sync();
        Ok(())
    }

    /// Deliver a full-speed IN token on endpoint 8. None means no response.
    pub fn usb_iso_in(&mut self, address: u8) -> Option<Vec<u8>> {
        self.sync();
        let d = &mut self.bus.usb.device;
        if d.address != address || !d.pull_up() || d.low || d.suspended.is_some() || d.driven != 0 {
            return None;
        }
        d.iso_in()
    }
    /// Deliver endpoint 8 data without a handshake, including a possible CRC error.
    pub fn usb_iso_out(&mut self, address: u8, data: &[u8], crc_ok: bool) -> Result<(), String> {
        self.sync();
        let d = &mut self.bus.usb.device;
        if d.address != address || !d.pull_up() || d.low || d.suspended.is_some() || d.driven != 0 {
            return Ok(());
        }
        d.iso_out(data, crc_ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ep0_shortcuts_follow_pulses_even_with_events_latched() {
        for last in [8, 16] {
            let mut d = Device::default();
            d.bus_reset(0);
            for (o, v) in [
                (0x500, 1),
                (0x700, RAM),
                (0x704, 1),
                (0x4c, 1),
                (0x200, 2 | last),
            ] {
                d.access(0, o, Some(v)).unwrap();
            }
            let out = Token {
                address: 0,
                ep: 0,
                kind: Kind::Out(Pid::Data0, Packet::new(b"x").unwrap()),
            };
            assert_eq!(d.token(1, out), Answer::Ack);
            d.handshake(2, true);
            d.apply_shortcuts(2).unwrap();
            assert_eq!(d.dma_due, Some(4));
            d.pulses = 0;
            let mut ram = [0];
            d.complete(&mut crate::bus::power::Dma {
                bytes: &mut ram,
                power: &Default::default(),
            })
            .unwrap();
            d.apply_shortcuts(4).unwrap();
            assert_eq!(ram, *b"x");
            assert_eq!(d.status, last == 8);
            assert_eq!(d.ep[1][0].armed, last == 16);
        }
        for first in [1, 4] {
            let mut d = Device::default();
            d.bus_reset(0);
            d.access(0, 0x500, Some(1)).unwrap();
            d.access(0, 0x200, Some(first)).unwrap();
            d.raise(DONE);
            d.apply_shortcuts(1).unwrap();
            assert_eq!(d.status, first == 4);
            assert_eq!(d.dma_due.is_some(), first == 1);
        }
    }

    #[test]
    fn set_address_waits_for_status_ack() {
        let mut d = Device::default();
        d.bus_reset(0);
        let setup = Token {
            address: 0,
            ep: 0,
            kind: Kind::Setup(Pid::Data0, [0, 5, 42, 0, 0, 0, 0, 0]),
        };
        assert_eq!(d.token(1, setup), Answer::Ack);
        d.handshake(2, true);
        let status = Token {
            kind: Kind::In,
            ..setup
        };
        for ack in [false, true] {
            assert_eq!(d.access(3, 0x470, None), Some(0));
            assert_eq!(
                d.token(3, status),
                Answer::Data(Pid::Data1, Packet::default())
            );
            d.handshake(4, ack);
        }
        assert_eq!(d.access(5, 0x470, None), Some(42));
        assert_eq!(d.token(6, setup), Answer::Silent);
    }

    #[test]
    fn out_ownership_and_interrupt() {
        let mut d = Device::default();
        let mut ram = [0; 8];
        for (o, v) in [
            (0x500, 1),
            (0x514, 3),
            (0x304, DATA),
            (0x714, RAM),
            (0x718, 2),
        ] {
            d.access(0, o, Some(v)).unwrap();
        }
        let t = Token {
            address: 0,
            ep: 1,
            kind: Kind::Out(Pid::Data0, Packet::new(b"usb").unwrap()),
        };
        assert_eq!(d.token(0, t), Answer::Nak);
        d.access(0, 0x4a4, Some(0)).unwrap();
        assert_eq!(d.token(0, t), Answer::Ack);
        d.handshake(1, true);
        assert!(d.events.irq());
        assert_eq!(d.access(0, 0x4a4, None), Some(3));
        assert_eq!(d.access(0, 0x2c, Some(1)), None);
        d.access(0, 0x718, Some(3)).unwrap();
        d.access(0, 0x2c, Some(1)).unwrap();
        assert_eq!(d.access(0, 0x714, Some(RAM + 1)), None);
        d.complete(&mut crate::bus::power::Dma {
            bytes: &mut ram,
            power: &Default::default(),
        })
        .unwrap();
        assert_eq!(&ram[..3], b"usb");
        assert_eq!(d.access(0, 0x71c, None), Some(3));
        assert_eq!(d.access(0, 0x2c, Some(1)), None);
        d.access(0, 0x510, Some(3)).unwrap();
        d.access(0, 0x618, Some(3)).unwrap();
        assert_eq!(d.access(0, 8, Some(1)), None);
    }
}

// PS v1.1 §6.35.11. ISO packets have no handshake or data toggle.
#[test]
fn iso_frames() {
    let mut d = Device::default();
    let mut ram = vec![0x55; 2048];
    for (o, v) in [
        (0x500, 1),
        (0x510, 256),
        (0x6a0, RAM),
        (0x6a4, 1023),
        (0x24, 1),
    ] {
        d.access(0, o, Some(v)).unwrap();
    }
    assert_eq!(d.started, 256);
    d.complete(&mut crate::bus::power::Dma {
        bytes: &mut ram,
        power: &Default::default(),
    })
    .unwrap();
    assert_ne!(d.events.flags & (1 << 11), 0);
    assert_eq!(d.iso_in(), Some(vec![0x55; 1023]));
    assert_eq!(d.iso_in(), None);
    d.access(0, 0x530, Some(1)).unwrap();
    assert_eq!(d.iso_in(), Some(vec![]));
    assert_eq!(d.access(0, 0x514, Some(256)), None);
    d.access(0, 0x51c, Some(128)).unwrap();
    d.access(0, 0x514, Some(256)).unwrap();
    assert!(d.iso_out(&[0; 513], true).is_err());
    d.iso_out(&[42; 512], false).unwrap();
    d.sof(0, 1);
    assert_eq!(d.cause & 1, 1);
    assert_eq!(d.access(0, 0x4c0, None), Some(512));
    for (o, v) in [(0x7a0, RAM), (0x7a4, 512), (0x48, 1)] {
        d.access(0, o, Some(v)).unwrap();
    }
    d.complete(&mut crate::bus::power::Dma {
        bytes: &mut ram,
        power: &Default::default(),
    })
    .unwrap();
    assert_eq!(&ram[..512], &[42; 512]);
    assert_ne!(d.events.flags & (1 << 20), 0);
    d.iso_out(&[], true).unwrap();
    assert_eq!(d.access(0, 0x4c0, None), Some(1 << 16));
}

// PS v1.1 §§6.35.7, 6.35.12. Only DPDMDRIVE samples the selected line state.
#[test]
fn usb_suspend_registers() {
    let mut d = Device {
        powered: true,
        ..Default::default()
    };
    d.access(0, 0x500, Some(1)).unwrap();
    d.suspend(5);
    assert_ne!(d.cause & 256, 0);
    d.access(5, 0x52c, Some(1)).unwrap();
    assert_eq!(d.access(6, 0x52c, None), Some(1));
    assert_eq!(d.access(6, 0x510, None), None);
    assert_eq!(d.access(6, 0x58, Some(1)), None);
    d.access(7, 0x52c, Some(0)).unwrap();
    assert_ne!(d.cause & 1024, 0);
    d.access(8, 0x508, Some(4)).unwrap();
    d.access(8, 0x58, Some(1)).unwrap();
    d.access(9, 0x508, Some(2)).unwrap();
    assert!(d.wakeup());
    d.access(10, 0x5c, Some(1)).unwrap();
    assert!(!d.wakeup());
    d.resume(11);
    assert_ne!(d.cause & 512, 0);
}
