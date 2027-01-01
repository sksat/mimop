//! RM §18.2.3. Firmware issues one token at a time. Only the SIE schedules frames.
use super::*;
use mimop::usb::link::{Peer, duration};

const FRAME: u64 = 48_000;
const SOF: u8 = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Flight {
    end: u64,
    answer: Answer,
    input: bool,
    overflow: bool,
    buffer: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Host {
    peer: Option<Peer>,
    attached: bool,
    mode: u8,
    setup: u8,
    pid: u8,
    rx: u8,
    tx: u8,
    len: u8,
    queued: bool,
    flight: Option<Flight>,
    frame: u16,
    next: Option<u64>,
    sof_end: Option<u64>,
}
impl Host {
    pub(super) fn clear(&mut self, reset: bool) {
        if reset {
            *self = Self {
                peer: self.peer.take(),
                ..Self::default()
            };
        } else {
            self.flight = None;
            self.queued = false;
        }
    }
    fn low(&self) -> bool {
        self.peer.as_ref().is_some_and(Peer::low_speed)
    }
    fn idle(&self) -> bool {
        self.flight.is_none() && self.sof_end.is_none()
    }
    pub(super) fn due(&self) -> u64 {
        [self.next, self.sof_end, self.flight.as_ref().map(|f| f.end)]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(u64::MAX)
    }
    pub(super) fn valid(&self) -> bool {
        self.frame < 2048
            && self.len <= 64
            && self.flight.as_ref().is_none_or(|f| {
                f.buffer < 20480
                    && match f.answer {
                        Answer::Data(_, p) => p.valid() && f.input,
                        _ => true,
                    }
            })
    }
}
impl Device {
    pub(crate) fn inherit_peer(&mut self, old: &mut Self) {
        self.host.peer = old.host.peer.take();
    }
    pub(super) fn hosting(&self) -> bool {
        self.base & 128 != 0 && !(self.suspended && self.base & 0xf6 == 0xb0)
    }
    pub(super) fn host_access(
        &mut self,
        o: usize,
        n: usize,
        w: Option<u32>,
        now: u64,
        ram: &[u8],
    ) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        if matches!(o, 24 | 28) && matches!(n, 2 | 4) {
            if v >= 20480 || v & 3 != 0 {
                return Err(format!("USBFS host DMA invalid offset {v:#x}"));
            }
            let dma = &mut self.dma[(o - 16) / 4];
            if w.is_some() {
                *dma = v;
            }
            return Ok(*dma);
        }
        if o == 8 && matches!(n, 1 | 2) && w.is_none() {
            return Ok(self.len.into());
        }
        if n != 1 {
            return Err(format!("USBFS host width {n} at +{o:#x}"));
        }
        let v = v as u8;
        let h = &mut self.host;
        let free = u8::from(h.idle()) << 5;
        let reset = self.port & 2 != 0;
        let r = match o {
            1 if w.is_none() => {
                let level = if reset || !h.attached {
                    0
                } else if h.low() {
                    16
                } else {
                    32
                };
                return Ok((self.port | level).into());
            }
            1 if v & !0xb7 == 0 => {
                if v & 2 != 0 && !reset {
                    if let Some(peer) = &mut h.peer {
                        peer.bus_reset(now / 4);
                    }
                    h.flight = None;
                    h.queued = false;
                    h.frame = 0;
                }
                self.port = v & 0x87;
                return Ok(self.port.into());
            }
            2 if v & !31 == 0 => &mut self.enable,
            3 => &mut self.address,
            5 if w.is_none() => {
                return Ok((free
                    | (u8::from(h.sof_end.is_some()) << 6)
                    | (u8::from(h.next.is_some_and(|at| at <= now)) << 7)
                    | (u8::from(reset) << 3)
                    | if h.attached {
                        1 | u8::from(h.low()) << 1
                    } else {
                        0
                    })
                .into());
            }
            6 => {
                self.flags &= !v;
                return Ok((self.flags | free | (self.status & 64)).into());
            }
            7 if w.is_none() => return Ok(self.status.into()),
            13 if v & !0x59 == 0 => &mut h.mode,
            0x26 if v & !64 == 0 => &mut h.setup,
            0x28 if w.is_none() => return Ok(h.pid.into()),
            0x28 if v == 0 => {
                h.queued = false;
                h.flight = None;
                &mut h.pid
            }
            0x28 if matches!(v >> 4, 1 | 9 | 13) => {
                if h.flight.is_some() || h.queued {
                    return Err("USBFS host token already active".into());
                }
                h.pid = v;
                h.queued = true;
                if let Err(e) = self.start_token(now, ram) {
                    self.host.queued = false;
                    return Err(e);
                }
                return Ok(v.into());
            }
            0x2a if v & !0x90 == 0 => &mut h.rx,
            0x2c if v <= 64 => &mut h.len,
            0x2e if v & !0x50 == 0 => &mut h.tx,
            _ => {
                return Err(format!(
                    "USBFS unsupported host register or mode +{o:#x} {w:x?}"
                ));
            }
        };
        if w.is_some() {
            *r = v;
        }
        Ok((*r).into())
    }

    fn start_token(&mut self, now: u64, ram: &[u8]) -> Result<(), String> {
        let h = &mut self.host;
        if !h.queued || !h.idle() || self.base & 8 != 0 && self.flags & TRANSFER != 0 {
            return Ok(());
        }
        let input = h.pid >> 4 == 9;
        let (enable, double, second, dma) = if input {
            (8, 1, h.rx & RX != 0, self.dma[2])
        } else {
            (64, 16, h.tx & TX != 0, self.dma[3])
        };
        if self.base & 7 != 1 || self.port & 3 != 1 || h.mode & enable == 0 {
            return Err("USBFS host port, DMA or endpoint disabled".into());
        }
        let buffer = dma as usize
            + if h.mode & double != 0 && second {
                64
            } else {
                0
            };
        if buffer >= ram.len() {
            return Err("USBFS host DMA bank outside SRAM".into());
        }
        let low = self.base & 64 != 0;
        let kind = if input {
            Kind::In
        } else {
            let pid = if h.tx & TX != 0 {
                Pid::Data1
            } else {
                Pid::Data0
            };
            let bytes = ram
                .get(buffer..buffer + h.len as usize)
                .ok_or("USBFS host TX DMA range")?;
            if low && bytes.len() > 8 {
                return Err("USBFS low-speed packet exceeds eight bytes".into());
            }
            if h.pid >> 4 == 13 {
                Kind::Setup(
                    pid,
                    bytes
                        .try_into()
                        .map_err(|_| "USBFS SETUP requires eight bytes")?,
                )
            } else {
                Kind::Out(pid, Packet::new(bytes).ok_or("USBFS OUT packet too large")?)
            }
        };
        let t = Token {
            address: self.address & 127,
            ep: h.pid & 15,
            kind,
        };
        let answer = if h.attached && h.low() == low && (self.port & 4 != 0) == low {
            h.peer
                .as_mut()
                .ok_or("USBFS missing peer")?
                .token(now / 4, t)
        } else {
            Answer::Silent
        };
        h.flight = Some(Flight {
            end: now + duration(t, answer) * if low { 32 } else { 4 },
            answer,
            input,
            overflow: false,
            buffer,
        });
        h.queued = false;
        Ok(())
    }
    pub(super) fn host_update(
        &mut self,
        now: u64,
        connected: bool,
        ram: &[u8],
    ) -> Result<(), String> {
        let h = &mut self.host;
        let attached = connected && h.peer.is_some();
        if attached != h.attached {
            h.attached = attached;
            self.flags |= RESET;
            if !attached {
                self.port &= !1;
                if h.flight.take().is_some() || h.queued {
                    self.flags |= TRANSFER;
                    self.status = 0;
                }
                h.queued = false;
            }
        }
        if h.setup & 64 != 0 && self.port & 3 == 1 && self.base & 6 == 0 {
            h.next.get_or_insert(now + FRAME);
        } else {
            h.next = None;
            h.sof_end = None;
        }
        self.start_token(now, ram)
    }
    pub(super) fn host_event(&mut self, now: u64, ram: &mut [u8]) -> Result<(), String> {
        let h = &mut self.host;
        if h.flight.as_ref().is_some_and(|f| f.end <= now) {
            let f = h.flight.take().unwrap();
            self.flags |= TRANSFER;
            if f.input {
                self.len = 0;
            }
            if f.overflow {
                self.flags |= 16;
            }
            self.status = match f.answer {
                Answer::Silent => 0,
                Answer::Nak => 10,
                Answer::Stall => 14,
                Answer::Ack => {
                    if h.tx & 16 != 0 {
                        h.tx ^= TX;
                    }
                    2
                }
                Answer::Data(pid, p) => {
                    let one = pid == Pid::Data1;
                    let matched = one == (h.rx & RX != 0);
                    if matched {
                        let bytes = p.bytes();
                        let dst = ram
                            .get_mut(f.buffer..f.buffer + bytes.len())
                            .ok_or("USBFS host RX DMA range")?;
                        dst.copy_from_slice(bytes);
                        self.len = bytes.len() as u8;
                        if h.rx & 16 != 0 {
                            h.rx ^= RX;
                        }
                    }
                    (if one { 11 } else { 3 }) | if matched { 64 } else { 0 }
                }
            };
            if let Some(peer) = &mut h.peer {
                peer.handshake(now / 4, !f.overflow);
            }
        }
        if h.sof_end.is_some_and(|at| at <= now) {
            h.sof_end = None;
            self.flags |= SOF;
            if let Some(peer) = &mut h.peer
                && !peer.low_speed()
            {
                peer.sof(now / 4, h.frame);
            }
            h.frame = (h.frame + 1) & 2047;
        }
        if h.next.is_some_and(|at| at <= now) {
            // A packet already on the wire finishes before the next frame.
            if let Some(f) = &h.flight {
                h.next = Some(f.end);
            } else {
                h.next = Some(now + FRAME);
                h.sof_end = Some(now + if self.port & 4 != 0 { 3 * 32 } else { 35 * 4 });
            }
        }
        self.start_token(now, ram)
    }
}
impl crate::System {
    /// Connect a device to the firmware-driven USBFS port, or unplug it.
    pub fn set_usb_peer(&mut self, peer: Option<Peer>) -> Result<(), String> {
        self.bus.now = self.now;
        self.bus.sync();
        let d = &mut self.bus.usb.device;
        if d.host.attached {
            d.host.peer = None;
            d.host_update(self.bus.cycles, false, &self.bus.ram)?;
        }
        d.host.peer = peer;
        self.bus.usb_config()?;
        self.bus.schedule(&mut self.hart.pfic)
    }
    /// Inject a FIFO overrun into the current IN data phase. The packet
    /// link cannot generate SRAM bus contention on its own.
    pub fn usb_host_fifo_overflow(&mut self) -> Result<(), String> {
        let f = self
            .bus
            .usb
            .device
            .host
            .flight
            .as_mut()
            .filter(|f| matches!(f.answer, Answer::Data(..)))
            .ok_or("USBFS has no IN data phase")?;
        f.overflow = true;
        f.answer = Answer::Silent;
        Ok(())
    }
    /// Queue input reports or collect bulk OUT data.
    pub fn usb_peer_mut(&mut self) -> Option<&mut Peer> {
        self.bus.usb.device.host.peer.as_mut()
    }
}
