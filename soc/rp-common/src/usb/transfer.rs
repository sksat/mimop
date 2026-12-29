use super::*;

const DOUBLE: u32 = 1 << 30;
const EACH: u32 = 1 << 29;
const BOTH: u32 = 1 << 28;
const AVAILABLE: u16 = 1 << 10;
const RESET: u16 = 1 << 12;
const FULL: u16 = 1 << 15;
const LAST: u16 = 1 << 14;
const PID: u16 = 1 << 13;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Pending {
    Setup([u8; 8]),
    Buffer {
        index: u8,
        second: bool,
        control: u32,
        half: u16,
        packet: Packet,
    },
}
impl Pending {
    pub(super) fn aborted(self, mask: u32) -> bool {
        matches!(self,Self::Buffer{index,..} if mask&(1<<index)!=0)
    }
    pub(super) fn valid(self, d: &Controller) -> bool {
        match self {
            Self::Setup(_) => true,
            Self::Buffer {
                index,
                second,
                control,
                half,
                packet,
            } => {
                index < 32
                    && !self.aborted(d.r[ABORT])
                    && packet.valid()
                    && control >> 31 != 0
                    && (!second || control & DOUBLE != 0)
                    && half & AVAILABLE != 0
                    && (half & FULL != 0) == (index & 1 == 0)
                    && if index & 1 == 0 {
                        packet.bytes().len() == usize::from(half & 1023)
                    } else {
                        packet.bytes().len() <= usize::from(half & 1023)
                    }
                    && data_offset(control, second) + packet.bytes().len() <= 4096
            }
        }
    }
}
fn data_offset(control: u32, second: bool) -> usize {
    (control as usize & 0xffc0) + 64 * usize::from(second)
}
enum Decision {
    Ignore,
    Reject(Answer, bool),
    Sequence,
    Overflow,
    Accept(Answer, Pending),
}
impl Controller {
    fn endpoint(&self, i: usize) -> u32 {
        if i < 2 {
            let sie = self.r[SIE];
            0x80000100
                | (sie & (DOUBLE | EACH | BOTH))
                | ((sie >> 14) & (1 << 17))
                | ((sie >> 11) & (1 << 16))
        } else {
            u32::from_le_bytes(self.ram[i * 4..i * 4 + 4].try_into().unwrap())
        }
    }
    fn decide(&self, t: Token) -> Decision {
        if !self.pull_up() || t.ep >= 16 || u32::from(t.address) != self.r[0] & 127 {
            return Decision::Ignore;
        }
        if let Kind::Setup(pid, b) = t.kind {
            return if t.ep != 0 {
                Decision::Ignore
            } else if pid == Pid::Data1 {
                Decision::Sequence
            } else {
                Decision::Accept(Answer::Ack, Pending::Setup(b))
            };
        }
        let input = t.kind == Kind::In;
        let index = t.ep * 2 + u8::from(!input);
        let bit = 1u32 << index;
        let control = self.endpoint(index as usize);
        let nak = Decision::Reject(
            Answer::Nak,
            control & (1 << 16) != 0 && self.r[EVENTS] & bit == 0,
        );
        if control >> 31 == 0 || self.r[ABORT] & bit != 0 {
            return nak;
        }
        let off = 128 + 4 * index as usize;
        let low = u16::from_le_bytes([self.ram[off], self.ram[off + 1]]);
        if low & 0x800 != 0 && (index >= 2 || self.r[ARM] & bit != 0) {
            return Decision::Reject(Answer::Stall, control & (1 << 17) != 0);
        }
        let second = control & DOUBLE != 0 && low & RESET == 0 && self.select & bit != 0;
        let half = if second {
            u16::from_le_bytes([self.ram[off + 2], self.ram[off + 3]])
        } else {
            low
        };
        if half & AVAILABLE == 0 || (half & FULL != 0) != input {
            return nak;
        }
        let pid = if half & PID != 0 {
            Pid::Data1
        } else {
            Pid::Data0
        };
        let n = usize::from(half & 1023);
        let base = data_offset(control, second);
        let (answer, packet) = if let Kind::Out(actual, p) = t.kind {
            if pid != actual {
                return Decision::Sequence;
            }
            if p.bytes().len() > n || base + p.bytes().len() > 4096 {
                return Decision::Overflow;
            }
            (Answer::Ack, p)
        } else {
            let Some(p) = self.ram.get(base..base + n).and_then(Packet::new) else {
                return Decision::Overflow;
            };
            (Answer::Data(pid, p), p)
        };
        Decision::Accept(
            answer,
            Pending::Buffer {
                index,
                second,
                control,
                half,
                packet,
            },
        )
    }
    fn finish(&mut self, index: u8, second: bool, control: u32, half: u16, packet: Packet) {
        let bit = 1 << index;
        let bytes = packet.bytes();
        let len = bytes.len() as u16;
        let out = index & 1 != 0;
        let short = self.newer() && out && len < half & 1023;
        if short {
            self.r[STATUS] |= 4096;
        }
        if out {
            let base = data_offset(control, second);
            self.ram[base..base + bytes.len()].copy_from_slice(bytes);
        } else {
            self.r[STATUS] |= 1 << 30;
        }
        if half & LAST != 0 {
            self.r[STATUS] |= 1 << 18;
        }
        let off = 128 + 4 * index as usize + 2 * usize::from(second);
        let status = half & (LAST | PID) | len | if out { FULL } else { 0 };
        self.ram[off..off + 2].copy_from_slice(&status.to_le_bytes());
        let stop = short && (index >= 2 || self.r[SIE] & (1 << 19) != 0);
        let next = if stop { second } else { !second };
        if control & DOUBLE != 0 && next {
            self.select |= bit
        } else {
            self.select &= !bit
        }
        if control & EACH != 0 || second && control & BOTH != 0 {
            if self.r[DONE] & bit == 0 {
                self.r[DONE] |= bit;
                if second {
                    self.r[CPU] |= bit;
                }
            } else if (self.r[CPU] & bit != 0) != second {
                self.queued |= bit;
            }
        }
    }
    fn error(&mut self, ep: u8, flag: u32) {
        self.r[STATUS] |= flag;
        if self.newer() {
            self.r[STATUS] |= 1 << 23;
            let shift = ep * 2;
            if flag == 1 << 27 {
                let count = &mut self.r[0x10c / 4];
                if (*count >> shift) & 3 != 3 {
                    *count += 1 << shift;
                }
            } else {
                self.r[0x110 / 4] |= if flag == 1 << 31 { 2 } else { 1 } << shift;
            }
        }
    }
}
impl UsbDevicePort for Controller {
    fn pull_up(&self) -> bool {
        self.cable
            && self.clock
            && self.r[MAIN] & 7 == 1
            && self.r[0x74 / 4] & 1 != 0
            && self.r[SIE] & 0x50000 == 0x10000
    }
    fn bus_reset(&mut self, _: u64) {
        self.cancel();
        self.select = 0;
        self.r[0] = 0;
        self.r[ARM] = 0;
        self.level(SUSPENDED, false, 1 << 14);
        self.r[STATUS] |= 1 << 19;
    }
    fn sof(&mut self, at: u64, frame: u16) {
        self.level(SUSPENDED, false, 1 << 14);
        self.r[0x48 / 4] = u32::from(frame & 2047);
        self.edges |= 1 << 17;
        if self.newer() {
            self.r[0x104 / 4] = timestamp(at);
        }
    }
    fn suspend(&mut self, _: u64) {
        self.level(SUSPENDED, true, 1 << 14);
    }
    fn resume(&mut self, _: u64) {
        self.level(SUSPENDED, false, 1 << 14);
        self.r[STATUS] |= 1 << 11;
    }
    fn can_skip_nak(&self, t: Token) -> bool {
        self.pending.is_none() && matches!(self.decide(t), Decision::Reject(Answer::Nak, false))
    }
    fn token(&mut self, at: u64, t: Token) -> Answer {
        // A fresh SETUP supersedes an unfinished EP0 transaction. Already
        // completed buffers precede SETUP_REC and remain pending until W1C.
        self.cancel();
        match self.decide(t) {
            Decision::Ignore => Answer::Silent,
            // Treat a repeated OUT PID as a lost ACK. Acknowledge the
            // duplicate without delivering bytes or moving the selector.
            Decision::Sequence => {
                self.error(t.ep, 1 << 31);
                Answer::Ack
            }
            Decision::Overflow => {
                self.error(t.ep, 1 << 26);
                Answer::Silent
            }
            Decision::Reject(a, signal) => {
                if signal {
                    self.r[EVENTS] |= 1 << (t.ep * 2 + u8::from(t.kind != Kind::In));
                }
                a
            }
            Decision::Accept(a, p) => {
                self.pending = Some(p);
                let watchdog = self.r[WATCHDOG];
                if watchdog & ENABLE != 0 {
                    self.deadline =
                        Some(at.saturating_add(u64::from(watchdog & 0x3ffff).div_ceil(4).max(1)));
                }
                a
            }
        }
    }
    fn handshake(&mut self, at: u64, ack: bool) {
        self.advance(at);
        self.deadline = None;
        match self.pending.take() {
            Some(Pending::Setup(b)) => {
                self.ram[..8].copy_from_slice(&b);
                self.r[ARM] = 0;
                self.select &= !3;
                self.r[STATUS] |= 1 << 17;
            }
            Some(Pending::Buffer {
                index,
                second,
                control,
                half,
                packet,
            }) => {
                if index & 1 == 0 && !ack {
                    self.error(index / 2, 1 << 27)
                } else {
                    self.finish(index, second, control, half, packet)
                }
            }
            None => {}
        }
    }
}
