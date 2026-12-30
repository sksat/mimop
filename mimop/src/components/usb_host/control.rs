use super::*;
use descriptor::{CONFIG_LENGTH, CONFIGURATION, DEVICE, DEVICE_LENGTH};
const CLASS_INTERFACE: u8 = 0x21;
const RECIPIENT_ENDPOINT: u8 = 2;
const CLEAR_FEATURE: u8 = 1;
const ENDPOINT_HALT: u8 = 0;
const SET_ADDRESS: u8 = 5;
const GET_DESCRIPTOR: u8 = 6;
const SET_CONFIGURATION: u8 = 9;
const SET_LINE_CODING: u8 = 0x20;
const SET_CONTROL_LINE_STATE: u8 = 0x22;

const CODING: [u8; 7] = [0, 194, 1, 0, 0, 0, 8];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Request {
    #[default]
    Idle,
    Probe,
    Device,
    Address,
    Header,
    Config,
    Configure,
    Coding,
    Lines,
    ClearHalt(u8),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    #[default]
    Setup,
    Data,
    Status,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Control {
    pub request: Request,
    pub size: u8,
    pub lines: bool,
    phase: Phase,
    pid: Pid,
    bytes: Vec<u8>,
    length: u16,
}
impl Host {
    pub(super) fn finish_clear(&mut self, success: bool) {
        if let Some(ep) = self.halted.pop_front() {
            if !success {
                // Give the other pipe a turn before retrying recovery.
                self.halted.push_back(ep);
            } else if ep & DIRECTION_IN != 0 {
                self.input_pid = Pid::Data0;
            } else {
                self.output_pid = Pid::Data0;
            }
        }
        self.start(Request::Idle);
        self.schedule_control();
    }
    pub(super) fn start(&mut self, request: Request) {
        use Request::*;
        let c = &mut self.control;
        c.request = request;
        c.phase = Phase::Setup;
        c.pid = Pid::Data1;
        c.bytes.clear();
        c.length = match request {
            Probe => {
                c.size = 8;
                8
            }
            Device => DEVICE_LENGTH.into(),
            Header => CONFIG_LENGTH.into(),
            Config => c.length,
            Coding => 7,
            Lines => {
                c.lines = !self.dtr_low;
                0
            }
            _ => 0,
        };
    }
    fn setup(&self) -> Option<[u8; 8]> {
        use Request::*;
        let c = &self.control;
        let [lo, hi] = c.length.to_le_bytes();
        Some(match c.request {
            Idle => return None,
            ClearHalt(ep) => [
                RECIPIENT_ENDPOINT,
                CLEAR_FEATURE,
                ENDPOINT_HALT,
                0,
                ep,
                0,
                0,
                0,
            ],
            Probe | Device => [DIRECTION_IN, GET_DESCRIPTOR, 0, DEVICE, 0, 0, lo, hi],
            Address => [0, SET_ADDRESS, 1, 0, 0, 0, 0, 0],
            Header | Config => [DIRECTION_IN, GET_DESCRIPTOR, 0, CONFIGURATION, 0, 0, lo, hi],
            Configure => [0, SET_CONFIGURATION, self.configuration, 0, 0, 0, 0, 0],
            Coding => [
                CLASS_INTERFACE,
                SET_LINE_CODING,
                0,
                0,
                self.cdc?.interface,
                0,
                7,
                0,
            ],
            Lines => [
                CLASS_INTERFACE,
                SET_CONTROL_LINE_STATE,
                u8::from(c.lines),
                0,
                self.cdc?.interface,
                0,
                0,
                0,
            ],
        })
    }
    pub(super) fn control_token(&self) -> Option<Token> {
        let setup = self.setup()?;
        let c = &self.control;
        let kind = match c.phase {
            Phase::Setup => Kind::Setup(Pid::Data0, setup),
            Phase::Data if c.request == Request::Coding => {
                Kind::Out(c.pid, Packet::new(&CODING).unwrap())
            }
            Phase::Status if setup[0] & DIRECTION_IN != 0 => {
                Kind::Out(Pid::Data1, Packet::default())
            }
            _ => Kind::In,
        };
        Some(Token {
            address: self.address,
            ep: 0,
            kind,
        })
    }
    pub(super) fn control_done(&mut self, f: Flight) -> Result<(), Status> {
        use Request::*;
        let c = &mut self.control;
        match (c.phase, f.token.kind, f.answer) {
            (Phase::Setup, Kind::Setup(..), Answer::Ack) => {
                c.phase = if c.length == 0 {
                    Phase::Status
                } else {
                    Phase::Data
                }
            }
            (Phase::Data, Kind::Out(..), Answer::Ack) => c.phase = Phase::Status,
            (Phase::Data, Kind::In, Answer::Data(pid, p)) => {
                if pid != c.pid {
                    return Ok(());
                }
                let n = c.length as usize;
                if c.bytes.len() + p.bytes().len() > n {
                    return Err(Status::Malformed);
                }
                c.bytes.extend(p.bytes());
                c.pid = pid.toggle();
                if c.bytes.len() == n || p.bytes().len() < c.size as usize {
                    c.phase = Phase::Status;
                }
            }
            (Phase::Status, Kind::In, Answer::Data(Pid::Data1, p)) if !p.bytes().is_empty() => {
                return Err(Status::Malformed);
            }
            (Phase::Status, Kind::In, Answer::Data(Pid::Data1, _))
            | (Phase::Status, Kind::Out(..), Answer::Ack) => {
                let b = &c.bytes;
                let next = match c.request {
                    Probe | Device => {
                        if b.len() != usize::from(c.length)
                            || b[..2] != [DEVICE_LENGTH, DEVICE]
                            || !matches!(b[7], 8 | 16 | 32 | 64)
                        {
                            return Err(Status::Malformed);
                        }
                        if c.request == Probe {
                            c.size = b[7];
                            Device
                        } else {
                            if c.size != b[7] || b[17] == 0 {
                                return Err(Status::Malformed);
                            }
                            Address
                        }
                    }
                    Address => {
                        self.address = 1;
                        self.control_at = self.frame + 3 * FRAME;
                        Header
                    }
                    Header => {
                        c.length = descriptor::header(b)? as u16;
                        self.configuration = b[5];
                        Config
                    }
                    Config => {
                        if b.len() != c.length as usize || b.get(5) != Some(&self.configuration) {
                            return Err(Status::Malformed);
                        }
                        self.cdc = descriptor::parse(b)?;
                        Configure
                    }
                    Configure => {
                        if self.cdc.is_some() {
                            Coding
                        } else {
                            self.status = Status::NoCdc;
                            Idle
                        }
                    }
                    ClearHalt(_) => {
                        self.finish_clear(true);
                        return Ok(());
                    }
                    Coding => Lines,
                    Lines => {
                        self.status = Status::Ready;
                        Idle
                    }
                    Idle => return Err(Status::Malformed),
                };
                self.start(next);
                self.schedule_control();
            }
            _ => return Err(Status::Malformed),
        }
        Ok(())
    }
    pub(super) fn valid_control(&self) -> bool {
        use Request::*;
        let c = &self.control;
        let (length, address) = match c.request {
            Idle => (0, self.address),
            Probe => (8, 0),
            Device => (DEVICE_LENGTH.into(), 0),
            Address => (0, 0),
            Header => (CONFIG_LENGTH.into(), 1),
            Config if c.length >= CONFIG_LENGTH.into() => (c.length, 1),
            Config => return false,
            ClearHalt(ep) if self.halted.front() != Some(&ep) => return false,
            ClearHalt(_) | Configure | Lines => (0, 1),
            Coding => (7, 1),
        };
        if c.request == Idle {
            return c.phase == Phase::Setup && c.bytes.is_empty() && c.length == 0;
        }
        let input = matches!(c.request, Probe | Device | Header | Config);
        if !matches!(c.size, 8 | 16 | 32 | 64)
            || self.setup().is_none()
            || (!input && !c.bytes.is_empty())
        {
            return false;
        }
        if matches!(
            c.request,
            Config | Configure | Coding | Lines | ClearHalt(_)
        ) != (self.configuration != 0)
        {
            return false;
        }
        let n = c.bytes.len();
        let size = usize::from(c.size);
        let progress = match c.phase {
            Phase::Setup => n == 0 && c.pid == Pid::Data1,
            Phase::Data => {
                n < usize::from(length)
                    && n.is_multiple_of(size)
                    && c.pid
                        == if (n / size).is_multiple_of(2) {
                            Pid::Data1
                        } else {
                            Pid::Data0
                        }
            }
            Phase::Status => true,
        };
        progress
            && c.length == length
            && self.address == address
            && c.bytes.len() <= usize::from(length)
    }
}
