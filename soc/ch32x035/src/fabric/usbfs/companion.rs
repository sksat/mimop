//! Only the upstream hart advances this cable. The device hart runs first
//! at equal 48 MHz ticks. Its convenience host must stay disconnected.
use super::*;
use crate::System;

impl System {
    pub fn set_usb_board(&mut self, mut board: System) -> Result<(), String> {
        if board.usb_board().is_some()
            || board.bus.usb.device.hosting()
            || board.bus.usb.cable
            || board.bus.usb.device.external
        {
            return Err("expected an unconnected USB device board".into());
        }
        board.bus.usb.wired = true;
        board.bus.usb.cable = true;
        board.bus.usb.device.external = true;
        board.bus.schedule_usb();
        self.set_usb_peer(None)?;
        self.bus.usb.device.host.board = Some(Box::new(board));
        self.bus.usb_config()?;
        self.bus.schedule(&mut self.hart.pfic)
    }
    pub fn usb_board(&self) -> Option<&System> {
        self.bus.usb.device.host.board.as_deref()
    }
    pub(crate) fn run_pair(&mut self, end: u64) -> Result<(), String> {
        if end < self.now {
            return Err("time reversal".into());
        }
        while self.next_cpu < end {
            self.step_one()?
        }
        self.now = end;
        Ok(())
    }
    pub(crate) fn clock_usb_board(&mut self) -> Result<(), String> {
        let div = self.bus.div();
        let Some(b) = self.bus.usb.device.host.board.as_mut() else {
            return Ok(());
        };
        let before = b.pull_up();
        if let Some(err) = b.bus.usb.device.error.take() {
            return Err(err);
        }
        let until = b.now.checked_add(div).ok_or("USB board clock overflow")?;
        b.run_until(until)?;
        if b.bus.usb.device.hosting() {
            return Err("two USB hosts on one cable".into());
        }
        if before != b.pull_up() {
            self.bus.usb_config()?;
            self.bus.schedule(&mut self.hart.pfic)?
        }
        Ok(())
    }
    fn usb_callback<R>(&mut self, f: impl FnOnce(&mut Device) -> R) -> R {
        let d = &mut self.bus.usb.device;
        std::mem::swap(&mut self.bus.ram, &mut d.ram);
        d.dma_limit = Some(self.bus.pioc.host_limit());
        let r = f(d);
        d.dma_limit = None;
        std::mem::swap(&mut self.bus.ram, &mut d.ram);
        self.hart.pfic.line(45, self.bus.usb_irq());
        r
    }
    pub(crate) fn valid_cable(&mut self) -> bool {
        let d = &mut self.bus.usb.device;
        if d.external {
            return false;
        }
        let Some(b) = d.host.board.as_mut() else {
            return true;
        };
        b.bus.usb.device.external
            && b.bus.usb.wired
            && b.bus.usb.cable
            && !b.bus.usb.device.hosting()
            && b.usb_board().is_none()
            && b.valid_cpu()
    }
}
impl UsbDevicePort for System {
    fn pull_up(&self) -> bool {
        self.bus.usb.device.pull_up()
    }
    fn bus_reset(&mut self, at: u64) {
        self.usb_callback(|d| d.bus_reset(at))
    }
    fn sof(&mut self, at: u64, frame: u16) {
        self.usb_callback(|d| d.sof(at, frame))
    }
    fn suspend(&mut self, at: u64) {
        self.usb_callback(|d| d.suspend(at))
    }
    fn resume(&mut self, at: u64) {
        self.usb_callback(|d| d.resume(at))
    }
    fn remote_wake(&self) -> bool {
        self.usb_wakeup_asserted()
    }
    fn token(&mut self, at: u64, t: Token) -> Answer {
        self.usb_callback(|d| d.token(at, t))
    }
    fn handshake(&mut self, at: u64, ack: bool) {
        self.usb_callback(|d| d.handshake(at, ack))
    }
    fn iso(&mut self, _at: u64, address: u8, ep: u8, data: &mut [u8]) -> Option<usize> {
        let kind = if ep & 128 != 0 {
            Kind::In
        } else {
            Kind::Out(Pid::Data0, Packet::new(data)?)
        };
        match self.usb_isochronous(Token {
            address,
            ep: ep & 15,
            kind,
        }) {
            Ok(Answer::Data(_, p)) => {
                let n = p.bytes().len();
                data.get_mut(..n)?.copy_from_slice(p.bytes());
                Some(n)
            }
            Ok(Answer::Silent) if ep & 128 == 0 => Some(data.len()),
            Err(e) => {
                self.bus.usb.device.error = Some(e);
                None
            }
            _ => None,
        }
    }
}
