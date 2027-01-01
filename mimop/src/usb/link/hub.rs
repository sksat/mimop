use super::*;
pub(super) const CONFIG: &[u8] = &[
    9, 2, 25, 0, 1, 1, 0, 224, 0, 9, 4, 0, 0, 1, 9, 0, 0, 0, 7, 5, 129, 3, 1, 0, 12,
];
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Port {
    pub child: Peer,
    connected: bool,
    status: u16,
    change: u16,
    reset: Option<u64>,
    split: Option<(u64, Token)>,
    result: Option<Answer>,
    replay: Option<(u8, u8)>,
}
impl Port {
    pub fn active(&self) -> bool {
        self.status & 0x117 == 0x103
    }
    pub fn due(&self) -> Option<u64> {
        self.reset.or(self.split.map(|s| s.0))
    }
    pub fn clear(&mut self) {
        self.status = 0;
        self.change = 0;
        self.cancel()
    }
    fn cancel(&mut self) {
        self.reset = None;
        self.split = None;
        self.replay = None;
        self.result = None
    }
    pub fn service(&mut self, at: u64) {
        if self.reset.is_some_and(|t| t <= at) {
            self.reset = None;
            self.status = (self.status & !16) | 2;
            self.change |= 16;
            self.child.bus_reset(at)
        }
        if let Some((due, t)) = self.split
            && due <= at
        {
            self.split = None;
            self.result = Some(self.child.token(due, t));
            self.child.handshake(due, true);
            if matches!(self.result, Some(Answer::Data(..))) && matches!(t.ep, 0 | 2) {
                self.replay = Some((self.child.address, t.ep));
            }
        }
    }
    pub fn valid(&self) -> bool {
        self.child.ports.is_empty()
            && self.child.valid_port()
            && self.status & !0x317 == 0
            && self.change & !23 == 0
            && (self.status & 1 != 0) == (self.connected && self.status & 256 != 0)
            && (self.status & 16 != 0) == self.reset.is_some()
            && (self.reset.is_none() || self.status & 3 == 1)
            && (self.split.is_none() && self.result.is_none() || self.active())
            && self
                .split
                .is_none_or(|(_, t)| self.result.is_none() && self.child.valid_token(t))
            && self.replay.is_none_or(|(address, ep)| {
                address == self.child.address
                    && matches!(ep, 0 | 2)
                    && matches!(self.result, Some(Answer::Data(..)))
            })
            && !matches!(self.result,Some(Answer::Data(_,p)) if !p.valid())
    }
    fn connect(&mut self, on: bool) {
        self.connected = on;
        if self.status & 256 != 0 {
            self.cancel();
            self.status = 256;
            if on {
                self.status |= 1 | if self.child.keyboard { 512 } else { 0 }
            }
            self.change |= 1
        }
    }
    pub fn feature(&mut self, at: u64, set: bool, f: u8) {
        match (set, f) {
            (true, 8) if self.status & 256 == 0 => {
                self.status = 256;
                self.connect(self.connected)
            }
            (false, 8) => self.clear(),
            (true, 4) if self.status & 1 != 0 => {
                self.cancel();
                self.status = (self.status & !6) | 16;
                self.reset = Some(at.saturating_add(120000))
            }
            (false, 1) => {
                self.status &= !2;
                self.cancel();
                self.status &= !16
            }
            (true, 2) if self.active() => {
                self.status |= 4;
                self.child.suspend(at)
            }
            (false, 2) if self.status & 4 != 0 => {
                self.status &= !4;
                self.change |= 4;
                self.child.resume(at)
            }
            (false, 16..=20) => self.change &= !(1 << (f - 16)),
            _ => {}
        }
    }
}
impl Peer {
    pub fn hub(speed: Speed, children: Vec<Self>) -> Result<Self, &'static str> {
        if speed == Speed::Low
            || !(1..=7).contains(&children.len())
            || children.iter().any(|d| !d.ports.is_empty())
        {
            return Err("expected one to seven devices on an FS or HS hub");
        }
        Ok(Self {
            high: speed == Speed::High,
            ports: children
                .into_iter()
                .map(|child| Port {
                    child,
                    connected: true,
                    status: 0,
                    change: 0,
                    reset: None,
                    split: None,
                    result: None,
                    replay: None,
                })
                .collect(),
            ..Self::default()
        })
    }
    pub(super) fn port(&mut self, n: u8) -> Option<&mut Port> {
        self.ports.get_mut(usize::from(n.checked_sub(1)?))
    }
    pub fn child(&mut self, n: u8) -> Option<&mut Self> {
        Some(&mut self.port(n)?.child)
    }
    pub fn connect_port(&mut self, n: u8, on: bool) -> Result<(), &'static str> {
        let port = self.port(n).ok_or("invalid USB port")?;
        if port.connected != on {
            port.connect(on);
        }
        Ok(())
    }
    pub(super) fn hub_request(&self, s: [u8; 8]) -> Option<Vec<u8>> {
        let p = || self.ports.get(usize::from(s[4].checked_sub(1)?));
        Some(match s {
            [160, 6, 0, 0 | 41, ..] => vec![9, 41, self.ports.len() as u8, 9, 0, 0, 0, 0, 255],
            [160, 0, ..] => vec![0; 4],
            [163, 0, 0, 0, _, 0, ..] => {
                let p = p()?;
                [p.status.to_le_bytes(), p.change.to_le_bytes()].concat()
            }
            [35, 3, 2 | 4 | 8, 0, _, 0, 0, 0] | [35, 1, 1 | 2 | 8 | 16..=20, 0, _, 0, 0, 0] => {
                p()?;
                vec![]
            }
            _ => return None,
        })
    }
    pub(super) fn interrupt(&self) -> Answer {
        let mask = self
            .ports
            .iter()
            .enumerate()
            .fold(0u8, |m, (i, p)| m | ((p.change != 0) as u8) << (i + 1));
        if mask == 0 {
            Answer::Nak
        } else {
            Answer::Data(self.tx, Packet::new(&[mask]).unwrap())
        }
    }
    pub fn start_split(&mut self, at: u64, n: u8, t: Token) -> Result<(), &'static str> {
        if !self.high {
            return Err("split requires HS hub");
        }
        let p = self.port(n).ok_or("invalid split port")?;
        if !p.active()
            || p.split.is_some()
            || (p.result.is_some() && p.replay != Some((t.address, t.ep)))
            || !p.child.valid_token(t)
        {
            return Err("invalid or busy translator");
        }
        p.replay = None;
        p.result = None;
        p.split = Some((
            at.saturating_add(if p.child.keyboard { 1500 } else { 750 }),
            t,
        ));
        Ok(())
    }
    /// None means NYET. Bulk and control IN data survive a lost complete-split.
    pub fn complete_split(&mut self, at: u64, n: u8) -> Option<Answer> {
        let p = self.port(n)?;
        p.service(at);
        if p.replay.is_some() {
            p.result
        } else {
            p.result.take()
        }
    }
    pub fn destination(&mut self, address: u8) -> Option<&mut Self> {
        if self.address == address || self.ports.is_empty() {
            return Some(self);
        }
        let mut matches = self
            .ports
            .iter_mut()
            .filter(|p| p.active() && p.child.address == address);
        let d = matches.next()?;
        matches.next().is_none().then_some(&mut d.child)
    }
}
