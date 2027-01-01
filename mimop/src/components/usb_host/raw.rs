use super::*;

/// Full-speed transfers. Endpoint addresses include the direction bit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Transfer {
    /// Bulk-only transport, LUN 0, 64-byte endpoints and 512-byte logical blocks.
    Sector {
        input: u8,
        output: u8,
        lba: u32,
        write: Option<Vec<u8>>,
    },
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
            Self::Sector {
                input,
                output,
                write,
                ..
            } => {
                valid(*input)
                    && input & 128 != 0
                    && valid(*output)
                    && output & 128 == 0
                    && write.as_ref().is_none_or(|v| v.len() == 512)
            }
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
    pub status: Status,
    pub paused: bool,
    pub configs: Vec<Vec<u8>>,
    pub count: u8,
    pub alternates: std::collections::BTreeMap<u8, u8>,
    pub active: Option<Transfer>,
    pub bytes: Vec<u8>,
    pub result: Option<Result<Vec<u8>, Status>>,
    pub toggle: u32,
    bot: Option<Bot>,
    tag: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Bot {
    Command { input: u8, data: Transfer },
    Data { input: u8, read: bool },
    Status(Vec<u8>),
}
impl Raw {
    fn start_sector(&mut self, input: u8, output: u8, lba: u32, write: Option<Vec<u8>>) {
        self.tag = self.tag.wrapping_add(1);
        let mut cbw = vec![0; 31];
        cbw[..4].copy_from_slice(b"USBC");
        cbw[4..8].copy_from_slice(&self.tag.to_le_bytes());
        cbw[8..12].copy_from_slice(&512u32.to_le_bytes());
        cbw[14] = 10;
        cbw[17..21].copy_from_slice(&lba.to_be_bytes());
        cbw[23] = 1;
        let data = if let Some(data) = write {
            cbw[15] = 0x2a;
            Transfer::Out {
                endpoint: output,
                size: 64,
                data,
            }
        } else {
            cbw[12] = 128;
            cbw[15] = 0x28;
            Transfer::In {
                endpoint: input,
                size: 64,
                length: 512,
            }
        };
        self.bot = Some(Bot::Command { input, data });
        self.active = Some(Transfer::Out {
            endpoint: output,
            size: 64,
            data: cbw,
        });
    }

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
        self.result = Some(match (self.bot.take(), result) {
            (Some(Bot::Command { input, data }), Ok(_)) => {
                self.bot = Some(Bot::Data {
                    input,
                    read: matches!(data, Transfer::In { .. }),
                });
                self.active = Some(data);
                return;
            }
            (Some(Bot::Data { input, read }), Ok(data)) if !read || data.len() == 512 => {
                self.bot = Some(Bot::Status(data));
                self.active = Some(Transfer::In {
                    endpoint: input,
                    size: 64,
                    length: 13,
                });
                return;
            }
            (Some(Bot::Status(data)), Ok(csw))
                if csw.len() == 13
                    && &csw[..4] == b"USBS"
                    && csw[4..8] == self.tag.to_le_bytes()
                    && csw[8..] == [0; 5] =>
            {
                Ok(data)
            }
            (Some(_), Ok(_)) => Err(Status::Malformed),
            (_, r) => r,
        });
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
pub(super) fn mask(ep: u8) -> u32 {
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
        if !matches!(self.raw.status, Status::Ready | Status::NoCdc)
            || self.raw.active.is_some()
            || self.raw.result.is_some()
            || self.control.request != Request::Idle
        {
            return Err("USB host busy or unconfigured");
        }
        if let Transfer::Sector {
            input,
            output,
            lba,
            write,
        } = t
        {
            self.raw.start_sector(input, output, lba, write);
            return Ok(());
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

// Keep the detached representation independent of optional host features.
pub(super) fn serialize<S: serde::Serializer>(session: &Raw, s: S) -> Result<S::Ok, S::Error> {
    (session.status != Status::Detached)
        .then_some(session)
        .serialize(s)
}
pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Box<Raw>, D::Error> {
    Ok(Option::<Box<Raw>>::deserialize(d)?.unwrap_or_default())
}
