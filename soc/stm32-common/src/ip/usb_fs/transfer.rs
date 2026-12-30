use super::*;
impl UsbDevicePort for Device {
    fn pull_up(&self) -> bool {
        self.connected
    }
    fn bus_reset(&mut self, _: u64) {
        if self.clock && self.active() {
            self.ep = [0; 8];
            self.pending = None;
            self.daddr = EF;
            self.istr = RESET;
        }
    }
    fn sof(&mut self, _: u64, n: u16) {
        if !self.clock || !self.active() {
            return;
        }
        self.fnr = n & 2047;
        self.istr |= SOF;
    }
    fn suspend(&mut self, _: u64) {
        self.istr |= SUSP;
    }
    fn resume(&mut self, _: u64) {
        self.istr |= WKUP;
    }
    fn token(&mut self, _: u64, t: Token) -> Answer {
        self.pending = None;
        if !self.clock
            || !self.connected
            || self.cntr & (FRES | PDWN) != 0
            || self.daddr != EF | u16::from(t.address)
        {
            return Answer::Silent;
        }
        let rx = t.kind != Kind::In;
        let mask = if rx { RX_VALID } else { TX_VALID };
        let Some(i) = self
            .ep
            .iter()
            .position(|e| e & EA == u16::from(t.ep) && e & mask != 0)
        else {
            return Answer::Silent;
        };
        let e = self.ep[i];
        let status = e & mask;
        if matches!(t.kind, Kind::Setup(..)) {
            if e & EP_TYPE != CONTROL || status == RX_NAK {
                return Answer::Silent;
            }
        } else if status != mask {
            return if status == RX_NAK || status == TX_NAK {
                Answer::Nak
            } else {
                Answer::Stall
            };
        }
        let Some((_, start, count)) = self.descriptor(i, rx) else {
            self.istr |= PMAOVR;
            return Answer::Silent;
        };
        let answer = if rx {
            let n = if let Kind::Out(pid, p) = t.kind {
                if (e & DTOG_RX != 0) != (pid == Pid::Data1) {
                    return Answer::Ack;
                }
                if e & (EP_KIND | EP_TYPE) == CONTROL | EP_KIND && !p.bytes().is_empty() {
                    return Answer::Stall;
                }
                p.bytes().len()
            } else {
                8
            };
            if n > capacity(count) || start + n.div_ceil(2) > 256 {
                self.istr |= PMAOVR;
                return Answer::Silent;
            }
            Answer::Ack
        } else {
            let n = usize::from(count & 1023);
            if n > 64 || start + n.div_ceil(2) > 256 {
                self.istr |= PMAOVR;
                return Answer::Silent;
            }
            let mut buf = [0; 64];
            for (dst, w) in buf.chunks_mut(2).zip(&self.ram[start..]) {
                dst.copy_from_slice(&w.to_le_bytes());
            }
            Answer::Data(
                if e & DTOG_TX != 0 {
                    Pid::Data1
                } else {
                    Pid::Data0
                },
                Packet::new(&buf[..n]).unwrap(),
            )
        };
        self.pending = Some((i, t.kind));
        answer
    }
    fn handshake(&mut self, _: u64, ack: bool) {
        let Some((i, kind)) = self.pending.take() else {
            return;
        };
        let data = match &kind {
            Kind::In => {
                if ack {
                    let e = &mut self.ep[i];
                    *e = ((*e ^ DTOG_TX) & !TX_VALID) | TX_NAK | CTR_TX;
                }
                return;
            }
            Kind::Setup(_, b) => b.as_slice(),
            Kind::Out(_, p) => p.bytes(),
        };
        let Some((slot, start, count)) = self.descriptor(i, true) else {
            return;
        };
        let Some(dst) = self.ram.get_mut(start..start + data.len().div_ceil(2)) else {
            self.istr |= PMAOVR;
            return;
        };
        for (w, b) in dst.iter_mut().zip(data.chunks(2)) {
            *w = u16::from_le_bytes([b[0], b.get(1).copied().unwrap_or(0)]);
        }
        self.ram[slot] = (count & !1023) | data.len() as u16;
        let ep = &mut self.ep[i];
        *ep = ((*ep ^ DTOG_RX) & !(RX_VALID | SETUP)) | RX_NAK | CTR_RX;
        if matches!(kind, Kind::Setup(..)) {
            *ep = (*ep & !TX_VALID) | TX_NAK | SETUP | DTOG_RX | DTOG_TX;
        }
    }
}
