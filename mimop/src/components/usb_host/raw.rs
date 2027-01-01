use super::*;

/// Full-speed transfers. Endpoint addresses include the direction bit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Transfer {
    Control {
        setup: [u8; 8],
        data: Vec<u8>,
    },
    In {
        endpoint: u8,
        size: u8,
        length: u16,
    },
    Out {
        endpoint: u8,
        size: u8,
        data: Vec<u8>,
    },
    Iso {
        endpoint: u8,
        data: Vec<u8>,
    },
}
impl Transfer {
    pub fn control(setup: [u8; 8], data: Vec<u8>) -> Self {
        Self::Control { setup, data }
    }
    pub fn alternate(interface: u8, setting: u8) -> Self {
        Self::control([1, 11, setting, 0, interface, 0, 0, 0], vec![])
    }
    pub fn configuration(value: u8) -> Self {
        Self::control([0, 9, value, 0, 0, 0, 0, 0], vec![])
    }
    pub fn string(index: u8, language: u16) -> Self {
        let [lo, hi] = language.to_le_bytes();
        Self::control([128, 6, index, 3, lo, hi, 255, 0], vec![])
    }
    pub fn set_report(interface: u8, id: u8, feature: bool, data: Vec<u8>) -> Self {
        let [lo, hi] = (data.len() as u16).to_le_bytes();
        Self::control(
            [
                0x21,
                9,
                id,
                if feature { 3 } else { 2 },
                interface,
                0,
                lo,
                hi,
            ],
            data,
        )
    }
    pub fn valid(&self) -> bool {
        let valid = |ep: u8| (1..=15).contains(&(ep & 127));
        match self {
            Self::Control { setup: s, data } => {
                data.len()
                    == if s[0] & 128 != 0 {
                        0
                    } else {
                        u16::from_le_bytes([s[6], s[7]]) as usize
                    }
            }
            Self::In { endpoint, size, .. } => {
                valid(*endpoint) && endpoint & 128 != 0 && (1..=64).contains(size)
            }
            Self::Out {
                endpoint,
                size,
                data,
            } => {
                valid(*endpoint)
                    && endpoint & 128 == 0
                    && (1..=64).contains(size)
                    && data.len() <= 65535
            }
            Self::Iso { endpoint, data } => valid(*endpoint) && data.len() <= 1023,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Raw {
    pub configs: Vec<Vec<u8>>,
    pub count: u8,
    pub active: Option<Transfer>,
    pub bytes: Vec<u8>,
    pub result: Option<Result<Vec<u8>, Status>>,
    pub toggle: u32,
}
impl Raw {
    pub fn token(&self, address: u8) -> Option<Token> {
        let (ep, kind) = match self.active.as_ref()? {
            Transfer::In { endpoint, .. } => (*endpoint & 15, Kind::In),
            Transfer::Out {
                endpoint,
                size,
                data,
            } => {
                let tail = data.get(self.bytes.len()..)?;
                let pid = self.pid(*endpoint);
                (
                    *endpoint,
                    Kind::Out(pid, Packet::new(&tail[..tail.len().min(*size as usize)])?),
                )
            }
            _ => return None,
        };
        Some(Token { address, ep, kind })
    }
    fn pid(&self, ep: u8) -> Pid {
        if self.toggle & mask(ep) == 0 {
            Pid::Data0
        } else {
            Pid::Data1
        }
    }
    pub fn finish(&mut self, result: Result<Vec<u8>, Status>) {
        self.active = None;
        self.bytes.clear();
        self.result = Some(result);
    }
    pub fn complete(&mut self, f: Flight) {
        match (&self.active, f.token.kind, f.answer) {
            (
                Some(Transfer::In {
                    endpoint,
                    size,
                    length,
                }),
                Kind::In,
                Answer::Data(pid, p),
            ) => {
                if self.pid(*endpoint) != pid {
                    return;
                }
                self.toggle ^= mask(*endpoint);
                self.bytes.extend(p.bytes());
                if self.bytes.len() > *length as usize {
                    self.finish(Err(Status::Malformed));
                    return;
                }
                if self.bytes.len() < *length as usize && p.bytes().len() == *size as usize {
                    return;
                }
                let b = std::mem::take(&mut self.bytes);
                self.finish(Ok(b))
            }
            (Some(Transfer::Out { endpoint, data, .. }), Kind::Out(_, p), Answer::Ack) => {
                self.toggle ^= mask(*endpoint);
                self.bytes.extend(p.bytes());
                if self.bytes.len() == data.len() {
                    self.finish(Ok(vec![]))
                }
            }
            _ => self.finish(Err(Status::Malformed)),
        }
    }
    pub fn reset_pid(&mut self, ep: u8) {
        self.toggle &= !mask(ep)
    }
}
fn mask(ep: u8) -> u32 {
    1 << ((ep & 15) * 2 + (ep >> 7))
}
impl Host {
    pub fn configurations(&self) -> &[Vec<u8>] {
        &self.raw.configs
    }
    pub fn submit(&mut self, t: Transfer) -> Result<(), &'static str> {
        if !t.valid() {
            return Err("invalid USB transfer");
        }
        if !matches!(self.status, Status::Ready | Status::NoCdc)
            || self.raw.active.is_some()
            || self.raw.result.is_some()
            || self.control.request != Request::Idle
        {
            return Err("USB host busy or unconfigured");
        }
        let control = matches!(t, Transfer::Control { .. });
        self.raw.active = Some(t);
        if control {
            self.start(Request::Raw)
        }
        Ok(())
    }
    pub fn result(&mut self) -> Option<Result<Vec<u8>, Status>> {
        self.raw.result.take()
    }
}
