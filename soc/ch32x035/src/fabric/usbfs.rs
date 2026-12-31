//! CH32X035 x0fs layout. Each direction has its own response and toggle in a shared byte.
use super::*;
use mimop::{
    time::Tick,
    usb::{
        Answer, Kind, Packet, Pid, Token, UsbDevicePort,
        link::{Controller, Link},
    },
};
use serde::{Deserialize, Serialize};

pub(super) const GATE: u32 = 1 << 12;
const RESET: u8 = 1;
const TRANSFER: u8 = 2;
const SUSPEND: u8 = 4;
const TX: u8 = 0x40;
const RX: u8 = 0x80;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    connected: bool,
    base: u8,
    port: u8,
    enable: u8,
    address: u8,
    flags: u8,
    status: u8,
    suspended: bool,
    len: u8,
    mode: [u8; 3],
    dma: [u32; 8],
    tx: [u8; 8],
    ctrl: [u8; 8],
    pending: Option<(Token, usize)>,
    #[serde(skip)]
    ram: Vec<u8>,
    #[serde(skip)]
    error: Option<String>,
}
impl Device {
    pub(super) fn valid(&self) -> bool {
        self.mode[0] & !0xc0 == 0
            && self.mode[1] & !0xcc == 0
            && self.mode[2] & !0x3f == 0
            && self.dma.iter().all(|a| a % 4 == 0 && *a < 20480)
            && self.ctrl.iter().all(|c| c & 32 == 0 && c & 3 != 1)
            && self.tx.iter().all(|&n| n <= 64)
            && self
                .pending
                .is_none_or(|(t, start)| t.ep < 8 && start < 20480)
    }
    fn mode(&self, i: usize) -> u8 {
        match i {
            0 => 3,
            1..=3 => self.mode[i / 2] >> (2 + 4 * (i % 2)) & 3,
            5..=7 => self.mode[2] >> (2 * (i - 5)) & 3,
            _ => 0,
        }
    }
    fn access(&mut self, o: usize, n: usize, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        if n == 4 && matches!(o, 0x10 | 0x14 | 0x18 | 0x1c | 0x54 | 0x58 | 0x5c) {
            let i = if o < 0x20 {
                (o - 0x10) / 4
            } else {
                5 + (o - 0x54) / 4
            };
            if w.is_some() {
                if v & 3 != 0 || v >= 20480 {
                    return Err(format!("USBFS UEP{i}_DMA invalid SRAM offset {v:#x}"));
                }
                self.dma[i] = v
            }
            return Ok(self.dma[i]);
        }
        if o == 8 && n == 2 && w.is_none() {
            return Ok(self.len.into());
        }
        if n != 1 {
            return Err(format!("USBFS unsupported width {n} at +{o:#x}"));
        }
        let v = v as u8;
        let r = match o {
            0 => {
                if v & 0xd0 != 0 {
                    return Err(format!(
                        "USBFS BASE_CTRL unsupported host, low speed or SYS_CTRL {v:#x}"
                    ));
                }
                if v & 6 != 0 {
                    self.flags = 0;
                    self.status = 0;
                    self.len = 0;
                    self.pending = None;
                    if v & 4 != 0 {
                        self.address = 0;
                        self.suspended = false;
                    }
                }
                &mut self.base
            }
            1 if v & !0x83 == 0 => &mut self.port,
            2 if v & !7 == 0 => &mut self.enable,
            3 => &mut self.address,
            5 if w.is_none() => return Ok(32 | (u32::from(self.suspended) * 4)),
            6 => {
                self.flags &= !v;
                return Ok((self.flags | 32 | (self.status & 64)).into());
            }
            7 if w.is_none() => return Ok(self.status.into()),
            12 if v & !0xc0 == 0 => &mut self.mode[0],
            13 if v & !0xcc == 0 => &mut self.mode[1],
            14 if v & !0x3f == 0 => &mut self.mode[2],
            12..=14 => {
                return Err(format!(
                    "USBFS unsupported shared EP4 or double buffer mode {v:#x}"
                ));
            }
            0x20..=0x32 | 0x64..=0x6e => {
                let i = if o < 0x40 {
                    (o - 0x20) / 4
                } else {
                    5 + (o - 0x64) / 4
                };
                match o % 4 {
                    0 if v <= 64 => &mut self.tx[i],
                    2 if v & 3 == 1 => {
                        return Err(format!("USBFS UEP{i}_CTRL isochronous IN is unsupported"));
                    }
                    2 if v & 32 == 0 => &mut self.ctrl[i],
                    _ => return Err(format!("USBFS UEP{i} unsupported length/control {v:#x}")),
                }
            }
            _ => return Err(format!("USBFS unsupported register or mode +{o:#x} {w:x?}")),
        };
        if w.is_some() {
            *r = v
        }
        Ok((*r).into())
    }
}
impl UsbDevicePort for Device {
    fn pull_up(&self) -> bool {
        self.connected && self.base & 0x26 == 0x20 && self.port & 1 != 0
    }
    fn bus_reset(&mut self, _: u64) {
        self.address = 0;
        self.pending = None;
        self.flags = RESET;
        self.status = 0;
        self.suspended = false;
        for c in &mut self.ctrl {
            *c &= !(TX | RX)
        }
    }
    fn sof(&mut self, _: u64, _: u16) {}
    fn suspend(&mut self, _: u64) {
        self.suspended = true;
        self.flags |= SUSPEND
    }
    fn resume(&mut self, _: u64) {
        self.suspended = false;
        self.flags |= SUSPEND
    }
    fn token(&mut self, _: u64, t: Token) -> Answer {
        let i = t.ep as usize;
        if self.address & 127 != t.address || i >= 8 {
            return Answer::Silent;
        }
        if self.flags & TRANSFER != 0 && self.base & 8 != 0 {
            return Answer::Nak;
        }
        let input = t.kind == Kind::In;
        let mode = self.mode(i);
        if mode & if input { 1 } else { 2 } == 0 {
            return Answer::Nak;
        }
        let c = self.ctrl[i];
        let len = match t.kind {
            Kind::Setup(Pid::Data0, _) if i == 0 => 8,
            Kind::Setup(..) => return Answer::Silent,
            Kind::In => self.tx[i] as usize,
            Kind::Out(_, p) => p.bytes().len(),
        };
        if !matches!(t.kind, Kind::Setup(..)) {
            match (if input { c } else { c >> 2 }) & 3 {
                3 => return Answer::Stall,
                2 => return Answer::Nak,
                _ => {}
            }
        }
        let start = self.dma[i] as usize + if i != 0 && input && mode == 3 { 64 } else { 0 };
        if self.base & 1 == 0 || start >= self.ram.len() || start + len > self.ram.len() || len > 64
        {
            self.error = Some(format!("USBFS UEP{i}_DMA disabled or out of bounds"));
            return Answer::Silent;
        }
        self.pending = Some((t, start));
        if input {
            Answer::Data(
                if c & TX == 0 { Pid::Data0 } else { Pid::Data1 },
                Packet::new(&self.ram[start..start + len]).unwrap(),
            )
        } else {
            Answer::Ack
        }
    }
    fn handshake(&mut self, _: u64, ack: bool) {
        let Some((t, start)) = self.pending.take() else {
            return;
        };
        let i = t.ep as usize;
        let Some(c) = self.ctrl.get_mut(i) else {
            self.error = Some("USBFS invalid pending endpoint".into());
            return;
        };
        let (kind, toggle, ok, bytes): (u8, u8, bool, &[u8]) = match &t.kind {
            Kind::In if !ack => return,
            Kind::In => (0x20, TX, true, &[]),
            Kind::Setup(_, s) => {
                *c |= TX | RX;
                (0xb0, 0, true, s)
            }
            Kind::Out(pid, p) => (0, RX, (*pid == Pid::Data1) == (*c & RX != 0), p.bytes()),
        };
        if ok {
            if t.kind != Kind::In {
                self.len = bytes.len() as u8;
                let Some(dst) = self.ram.get_mut(start..start.saturating_add(bytes.len())) else {
                    self.error = Some("USBFS invalid DMA completion".into());
                    return;
                };
                dst.copy_from_slice(bytes)
            }
            // A receive NYET accepts this packet but asks the sender to wait before the next.
            if toggle == RX && *c & 12 == 4 {
                *c = (*c & !12) | 8;
            }
            if *c & 16 != 0 {
                *c ^= toggle
            }
        }
        self.status = t.ep | kind | if ok { 64 } else { 0 };
        self.flags |= TRANSFER;
    }
}
impl Controller for Fabric {
    type Device = Device;
    fn link(&self) -> &Link<Device> {
        &self.usb
    }
    fn link_mut(&mut self) -> &mut Link<Device> {
        &mut self.usb
    }
    fn change_cable(&mut self, plugged: bool) {
        self.usb.cable = plugged;
    }
    fn schedule_usb(&mut self) {
        self.usb.device.connected = self.usb.wired
            && self.usb.cable
            && self.ahb & GATE != 0
            && !self.usb_reset
            && self.div() == 1
            && self.afio_ctl & 0x80 != 0
            && self.afio_ctl & 12 != 0
            && self.gpio[2].input(16)
            && self.gpio[2].input(17);
        self.usb.schedule(Tick(self.cycles), 48_000_000);
        self.usb_due = self.usb.due.map_or(u64::MAX, |t| t.0);
        self.due = self.deadline()
    }
}
impl Fabric {
    pub(super) fn usb_access(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        if self.ahb & GATE == 0 || self.usb_reset {
            return Err("USBFS clock gated or in reset".into());
        }
        self.usb.device.access((a & 1023) as usize, n, w)
    }
    pub(super) fn usb_config(&mut self) -> Result<(), String> {
        if self.usb_reset {
            self.usb.device = Default::default()
        }
        if self.afio_ctl & 0x80 != 0 && self.afio_ctl & 3 != 0 {
            return Err("USBFS AFIO_CTLR.UDM_PUE low-speed pull-up is unsupported".into());
        }
        if self.usb.device.base & 32 != 0 && self.ahb & GATE != 0 && self.div() != 1 {
            return Err("USBFS requires 48 MHz HCLK".into());
        }
        self.schedule_usb();
        Ok(())
    }
    pub(crate) fn usb_event(&mut self) -> Result<(), String> {
        if self.usb_due <= self.cycles {
            // Lend SRAM only for the synchronous host callback.
            std::mem::swap(&mut self.ram, &mut self.usb.device.ram);
            self.usb.step();
            std::mem::swap(&mut self.ram, &mut self.usb.device.ram);
            if let Some(err) = self.usb.device.error.take() {
                return Err(err);
            }
            self.schedule_usb()
        }
        Ok(())
    }
    pub(super) fn usb_irq(&self) -> bool {
        self.ahb & GATE != 0 && self.usb.device.flags & self.usb.device.enable != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bidirectional_dma_and_automatic_toggle() {
        let mut d = Device {
            ram: vec![0; 128],
            ..Default::default()
        };
        for (o, v) in [(0, 0x29), (12, 0xc0), (0x26, 16), (0x24, 2)] {
            d.access(o, 1, Some(v)).unwrap();
        }
        let p = Packet::new(b"ab").unwrap();
        let out = Token {
            ep: 1,
            address: 0,
            kind: Kind::Out(Pid::Data0, p),
        };
        assert_eq!(d.token(1, out), Answer::Ack);
        assert_eq!(d.ram[0], 0);
        d.handshake(2, true);
        assert_eq!(&d.ram[..2], b"ab");
        assert_eq!(d.status, 0x41);
        assert_eq!(d.ctrl[1], 16 | RX);
        let input = Token {
            kind: Kind::In,
            ..out
        };
        assert_eq!(d.token(3, input), Answer::Nak);
        d.access(6, 1, Some(TRANSFER.into())).unwrap();
        d.ram[64..66].copy_from_slice(b"ab");
        for ack in [false, true] {
            assert_eq!(d.token(4, input), Answer::Data(Pid::Data0, p));
            d.handshake(5, ack);
            assert_eq!(d.ctrl[1] & TX != 0, ack);
        }
        assert_eq!(d.status, 0x61);
        d.access(6, 1, Some(2)).unwrap();
        d.access(0x26, 1, Some(0x14)).unwrap();
        assert_eq!(d.token(6, out), Answer::Ack);
        d.handshake(7, true);
        d.access(6, 1, Some(2)).unwrap();
        assert_eq!(d.token(8, out), Answer::Nak);
        assert!(d.access(0x26, 1, Some(1)).is_err());
        assert!(d.access(0x14, 4, Some(20480)).is_err());
        assert!(d.access(0, 1, Some(0x80)).is_err());
        assert!(d.access(12, 1, Some(0x10)).is_err());
    }
    #[test]
    fn usbfs_interrupt_follows_enable_and_w1c() {
        let mut bus = Fabric::default();
        let mut p = Pfic::default();
        bus.usb.device.bus_reset(0);
        bus.schedule(&mut p).unwrap();
        assert_eq!(p.access(0x24, 4, None).unwrap(), 0);
        bus.access(0x40023402, 1, Some(7)).unwrap();
        bus.schedule(&mut p).unwrap();
        assert_eq!(p.access(0x24, 4, None).unwrap(), 1 << 13);
        bus.access(0x40023406, 1, Some(1)).unwrap();
        assert!(!bus.usb_irq());
        bus.usb.device.suspend(0);
        assert!(bus.usb_irq());
        assert_eq!(bus.access(0x40023405, 1, None).unwrap() & 4, 4);
        bus.usb.device.resume(0);
        assert_eq!(bus.access(0x40023405, 1, None).unwrap() & 4, 0);
        assert_eq!(bus.due, u64::MAX);
    }
}
