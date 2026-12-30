use super::*;
impl Endpoint {
    fn advance(&mut self, len: u32, short: bool) -> bool {
        self.pid = self.pid.toggle();
        let remaining = (self.size & XFRSIZ).saturating_sub(len);
        let packets = (self.size >> 19 & 1023).saturating_sub(1);
        self.size = (self.size & 0xe0000000) | (packets * PKTCNT) | remaining;
        if short || packets == 0 || remaining == 0 {
            self.disable();
            true
        } else {
            false
        }
    }
}
impl<const N: usize> Device<N> {
    fn receive(&mut self, i: usize, p: Packet, setup: bool) {
        let len = p.bytes().len() as u32;
        let ep = &mut self.output[i];
        let mut status = i as u32 | len << 4;
        let completion = if setup {
            self.input[i].disable();
            self.input[i].ctl &= !STALL;
            self.input[i].pid = Pid::Data1;
            ep.ctl &= !STALL;
            ep.pid = Pid::Data1;
            if ep.int & STUP != 0 || self.status.contains(&(4 << 17)) {
                ep.int |= B2BSTUP;
            }
            if ep.size >> 29 != 0 {
                ep.size -= 1 << 29;
            }
            status |= 6 << 17;
            Some(4)
        } else {
            status |= 2 << 17 | if ep.pid == Pid::Data1 { 2 << 15 } else { 0 };
            ep.advance(len, len < ep.mps(i)).then_some(3)
        };
        self.status.push_back(status);
        for chunk in p.bytes().chunks(4) {
            let mut b = [0; 4];
            b[..chunk.len()].copy_from_slice(chunk);
            self.rx.push_back(u32::from_le_bytes(b));
        }
        if let Some(code) = completion {
            self.status.push_back(code << 17 | i as u32);
        }
    }
}
impl<const N: usize> UsbDevicePort for Device<N> {
    fn pull_up(&self) -> bool {
        self.connected
            && self.session()
            && self.gusbcfg & self.instance.caps().phy != 0
            && self.gccfg & PWRDWN != 0
            && self.dctl & SDIS == 0
            && self.pcgcctl & 3 == 0
    }
    fn bus_reset(&mut self, _: u64) {
        self.reset_transfers();
        self.gintsts = USBRST;
        self.enumerating = true;
    }
    fn sof(&mut self, _: u64, frame: u16) {
        if self.enumerating {
            self.enumerating = false;
            self.gintsts |= ENUMDNE;
        }
        self.dsts = u32::from(frame) << 8 | 6;
        self.gintsts |= SOF;
    }
    fn suspend(&mut self, _: u64) {
        self.dsts |= 1;
        self.gintsts |= USBSUSP;
    }
    fn resume(&mut self, _: u64) {
        self.dsts &= !1;
        self.gintsts |= WKUPINT;
    }
    fn token(&mut self, _: u64, t: Token) -> Answer {
        self.pending = None;
        let i = usize::from(t.ep);
        if !self.pull_up()
            || i >= self.instance.caps().endpoints
            || t.address
                != self
                    .status_address
                    .unwrap_or(((self.dcfg & DAD) >> 4) as u8)
        {
            return Answer::Silent;
        }
        let input = t.kind == Kind::In;
        let ep = if input {
            &self.input[i]
        } else {
            &self.output[i]
        };
        let packet = if let Kind::Setup(Pid::Data0, b) = t.kind {
            if i != 0 {
                return Answer::Silent;
            }
            Packet::new(&b).unwrap()
        } else {
            if ep.ctl & STALL != 0 {
                return Answer::Stall;
            }
            if ep.ctl & (EPENA | NAKSTS) != EPENA
                || self.dctl & (if input { GINSTS } else { GONSTS }) != 0
                || i != 0 && ep.ctl & USBAEP == 0
            {
                return Answer::Nak;
            }
            match t.kind {
                Kind::In => {
                    let n = (ep.size & XFRSIZ).min(ep.mps(i)) as usize;
                    let f = &self.tx[i];
                    if f.data.len() < n.div_ceil(4) {
                        return Answer::Nak;
                    }
                    let mut b = [0; 64];
                    for (dst, word) in b.chunks_mut(4).zip(&f.data) {
                        dst.copy_from_slice(&word.to_le_bytes());
                    }
                    Packet::new(&b[..n]).unwrap()
                }
                Kind::Out(pid, p) => {
                    if pid != ep.pid {
                        return Answer::Ack;
                    }
                    p
                }
                _ => return Answer::Silent,
            }
        };
        if !input
            && self.status.len() + self.rx.len() + 2 + packet.bytes().len().div_ceil(4)
                > self.rx_size.min(self.instance.caps().words) as usize
        {
            return Answer::Nak;
        }
        self.pending = Some((i, t.kind, packet));
        if input {
            Answer::Data(ep.pid, packet)
        } else {
            Answer::Ack
        }
    }
    fn handshake(&mut self, _: u64, ack: bool) {
        let Some((i, kind, p)) = self.pending.take() else {
            return;
        };
        if kind == Kind::In {
            if ack {
                if i == 0 {
                    self.status_address = None;
                }
                let f = &mut self.tx[i];
                for _ in 0..p.bytes().len().div_ceil(4) {
                    f.data.pop_front();
                }
                let ep = &mut self.input[i];
                if ep.advance(p.bytes().len() as u32, false) {
                    ep.int |= XFRC;
                }
            }
        } else {
            if let Kind::Setup(_, b) = kind {
                self.status_address =
                    matches!(b, [0, 5, _, 0, 0, 0, 0, 0]).then_some(((self.dcfg & DAD) >> 4) as u8);
            }
            self.receive(i, p, matches!(kind, Kind::Setup(..)));
        }
    }
}
