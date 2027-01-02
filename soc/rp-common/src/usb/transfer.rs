use super::*;

pub(super) const EP_ENABLE: u32 = 1 << 31;
pub(super) const EP0_BUFFER: u32 = 0x100;
pub(super) const BUFFER_ADDRESS: usize = 0xffc0;
pub(super) const BUFFER_CONTROL: usize = 0x80;
pub(super) const INT_STALL: u32 = 1 << 17;
pub(super) const INT_NAK: u32 = 1 << 16;
pub(super) const LENGTH: u16 = 0x3ff;
pub(super) const STALL: u16 = 1 << 11;
pub(super) const DOUBLE_BUFFERED: u32 = 1 << 30;
pub(super) const INT_PER_BUFFER: u32 = 1 << 29;
pub(super) const INT_PER_DOUBLE_BUFFER: u32 = 1 << 28;
pub(super) const AVAILABLE: u16 = 1 << 10;
pub(super) const RESET_BUFF: u16 = 1 << 12;
pub(super) const FULL: u16 = 1 << 15;
pub(super) const LAST: u16 = 1 << 14;
pub(super) const PID: u16 = 1 << 13;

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
                    && !self.aborted(d.registers[EP_ABORT])
                    && packet.valid()
                    && control & EP_ENABLE != 0
                    && (!second || control & DOUBLE_BUFFERED != 0)
                    && half & AVAILABLE != 0
                    && (half & FULL != 0) == (index & 1 == 0)
                    && if index & 1 == 0 {
                        packet.bytes().len() == usize::from(half & LENGTH)
                    } else {
                        packet.bytes().len() <= usize::from(half & LENGTH)
                    }
                    && data_offset(control, second) + packet.bytes().len() <= 4096
            }
        }
    }
}
fn data_offset(control: u32, second: bool) -> usize {
    (control as usize & BUFFER_ADDRESS) + 64 * usize::from(second)
}
pub(super) fn is_iso(control: u32) -> bool {
    (control >> 26) & 3 == 1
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
            let sie = self.registers[SIE_CTRL];
            EP_ENABLE
                | EP0_BUFFER
                | (sie & (DOUBLE_BUFFERED | INT_PER_BUFFER | INT_PER_DOUBLE_BUFFER))
                | if sie & SIE_CTRL_EP0_INT_STALL != 0 {
                    INT_STALL
                } else {
                    0
                }
                | if sie & SIE_CTRL_EP0_INT_NAK != 0 {
                    INT_NAK
                } else {
                    0
                }
        } else {
            u32::from_le_bytes(self.ram[i * 4..i * 4 + 4].try_into().unwrap())
        }
    }
    pub(super) fn corrupt_in_ack(&mut self, e15: bool) -> bool {
        if !matches!(self.pending,Some(Pending::Buffer{index,..}) if index&1==0) {
            return false;
        }
        let (e2, e5) = match self.variant {
            Silicon::Rp2040 => (false, false),
            Silicon::Early { e2, e5, .. } => (e2, e5),
            _ => return false,
        };
        self.cancel();
        if e15 {
            self.variant = Silicon::Hung { e2, e5 };
        }
        true
    }
    fn reset_busy(&mut self, at: u64) -> bool {
        if matches!(self.variant, Silicon::Hung { .. }) {
            return true;
        }
        self.end_reset(at);
        let Some(until) = self.reset_until() else {
            return false;
        };
        self.set_reset_until(Some(until.max(at.saturating_add(RESET_IDLE))));
        true
    }
    pub fn inject_error(&mut self, error: BusError) -> bool {
        let ep = match self.pending {
            Some(Pending::Setup(_)) => 0,
            Some(Pending::Buffer { index, .. }) => index / 2,
            None => return false,
        };
        self.cancel();
        self.error(
            ep,
            match error {
                BusError::Crc => SIE_STATUS_CRC_ERROR,
                BusError::BitStuff => SIE_STATUS_BIT_STUFF_ERROR,
                BusError::Timeout => SIE_STATUS_RX_TIMEOUT,
                BusError::Sequence => SIE_STATUS_DATA_SEQ_ERROR,
            },
        );
        true
    }
    fn decide(&self, t: Token) -> Decision {
        if !self.pull_up()
            || t.ep >= 16
            || u32::from(t.address) != self.registers[ADDR_ENDP] & ADDR_ENDP_ADDRESS
        {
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
            control & INT_NAK != 0 && self.registers[EP_STATUS_STALL_NAK] & bit == 0,
        );
        if control & EP_ENABLE == 0 || self.registers[EP_ABORT] & bit != 0 {
            return nak;
        }
        let off = BUFFER_CONTROL + 4 * index as usize;
        let low = u16::from_le_bytes([self.ram[off], self.ram[off + 1]]);
        if low & STALL != 0 && (index >= 2 || self.registers[EP_STALL_ARM] & bit != 0) {
            return Decision::Reject(Answer::Stall, control & INT_STALL != 0);
        }
        let second =
            control & DOUBLE_BUFFERED != 0 && low & RESET_BUFF == 0 && self.select & bit != 0;
        let half = if second {
            u16::from_le_bytes([self.ram[off + 2], self.ram[off + 3]])
        } else {
            low
        };
        if half & AVAILABLE == 0 || (half & FULL != 0) != input {
            return nak;
        }
        if is_iso(control) {
            return Decision::Ignore;
        }
        let pid = if half & PID != 0 {
            Pid::Data1
        } else {
            Pid::Data0
        };
        let n = usize::from(half & LENGTH);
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
    fn finish(&mut self, index: u8, second: bool, control: u32, half: u16, len: u16) {
        let bit = 1 << index;

        let out = index & 1 != 0;
        let short = self.is_rp2350() && out && len < half & LENGTH;
        if short {
            self.registers[SIE_STATUS] |= SIE_STATUS_RX_SHORT_PACKET;
        }
        if !out && !is_iso(control) {
            self.registers[SIE_STATUS] |= SIE_STATUS_ACK_REC;
        }
        if half & LAST != 0 {
            self.registers[SIE_STATUS] |= SIE_STATUS_TRANS_COMPLETE;
        }
        let off = BUFFER_CONTROL + 4 * index as usize + 2 * usize::from(second);
        let status = half & (LAST | PID) | len | if out { FULL } else { 0 };
        self.ram[off..off + 2].copy_from_slice(&status.to_le_bytes());
        // §12.7.2.2.3 names no control for the other endpoints, and the USB boot loader of the boot
        // ROM relies on them to go on to the other buffer after the 31 bytes of a mass storage
        // command.
        let stop =
            short && index < 2 && self.registers[SIE_CTRL] & SIE_CTRL_EP0_STOP_ON_SHORT_PACKET != 0;
        let next = if stop { second } else { !second };
        if control & DOUBLE_BUFFERED != 0 && next {
            self.select |= bit
        } else {
            self.select &= !bit
        }
        if control & INT_PER_BUFFER != 0 || second && control & INT_PER_DOUBLE_BUFFER != 0 {
            if self.registers[BUFF_STATUS] & bit == 0 {
                self.registers[BUFF_STATUS] |= bit;
                if second {
                    self.registers[BUFF_CPU_SHOULD_HANDLE] |= bit;
                }
            } else if (self.registers[BUFF_CPU_SHOULD_HANDLE] & bit != 0) != second {
                self.queued |= bit;
            }
        }
    }
    pub(super) fn error(&mut self, ep: u8, flag: u32) {
        self.registers[SIE_STATUS] |= flag;
        if self.is_rp2350() {
            self.registers[SIE_STATUS] |= SIE_STATUS_ENDPOINT_ERROR;
            let shift = ep * 2;
            if flag == SIE_STATUS_RX_TIMEOUT {
                let count = &mut self.registers[EP_TX_ERROR];
                if (*count >> shift) & 3 != 3 {
                    *count += 1 << shift;
                }
            } else {
                self.registers[EP_RX_ERROR] |= if flag == SIE_STATUS_DATA_SEQ_ERROR {
                    2
                } else {
                    1
                } << shift;
            }
        }
    }
}
impl UsbDevicePort for Controller {
    fn remote_wake(&self) -> bool {
        self.remote_wake
    }
    fn iso(&mut self, at: u64, address: u8, endpoint: u8, data: &mut [u8]) -> Option<usize> {
        let ep = endpoint & 127;
        let input = endpoint & 128 != 0;
        if !(1..16).contains(&ep)
            || !self.pull_up()
            || u32::from(address) != self.registers[ADDR_ENDP] & 127
            || self.reset_busy(at)
        {
            return None;
        }
        let index = ep * 2 + u8::from(!input);
        let bit = 1 << index;
        let ctrl = self.endpoint(index as usize);
        if !is_iso(ctrl) || ctrl & EP_ENABLE == 0 || self.registers[EP_ABORT] & bit != 0 {
            return None;
        }
        self.cancel();
        let off = BUFFER_CONTROL + 4 * index as usize;
        let low = u16::from_le_bytes(self.ram[off..off + 2].try_into().unwrap());
        if low & STALL != 0 {
            if ctrl & INT_STALL != 0 {
                self.registers[EP_STATUS_STALL_NAK] |= bit;
            }
            return None;
        }
        let second = ctrl & DOUBLE_BUFFERED != 0 && low & RESET_BUFF == 0 && self.select & bit != 0;
        let half = if second {
            u16::from_le_bytes(self.ram[off + 2..off + 4].try_into().unwrap())
        } else {
            low
        };
        if half & AVAILABLE == 0 || (half & FULL != 0) != input {
            return None;
        }
        let base =
            (ctrl as usize & BUFFER_ADDRESS) + if second { 128 << ((half >> 11) & 3) } else { 0 };
        let capacity = usize::from(half & LENGTH);
        let n = if input { capacity } else { data.len() };
        if n > capacity || base + n > self.ram.len() {
            self.error(ep, SIE_STATUS_RX_OVERFLOW);
            return None;
        }
        let bytes = data.get_mut(..n)?;
        if input {
            bytes.copy_from_slice(&self.ram[base..base + n])
        } else {
            self.ram[base..base + n].copy_from_slice(bytes)
        }
        self.finish(index, second, ctrl, half & !PID, n as u16);
        Some(n)
    }
    fn pull_up(&self) -> bool {
        self.attached()
    }
    fn bus_reset(&mut self, at: u64) {
        if self.on_digital_pads() {
            return;
        }
        // The host starts 10 ms of SE0 here, followed by E5's idle interval.
        if let Silicon::Early {
            e5: true,
            idle_until,
            ..
        } = &mut self.variant
        {
            *idle_until = Some(at.saturating_add(120000 + RESET_IDLE));
        }
        self.refresh();
        self.cancel();
        self.idle = None;
        self.remote_wake = false;
        self.select = 0;
        self.registers[ADDR_ENDP] = 0;
        self.registers[EP_STALL_ARM] = 0;
        self.update_status(SIE_STATUS_SUSPENDED, false, INTR_DEV_SUSPEND);
        self.registers[SIE_STATUS] |= SIE_STATUS_BUS_RESET;
    }
    fn sof(&mut self, at: u64, frame: u16) {
        if self.on_digital_pads() || self.reset_busy(at) {
            return;
        }
        self.update_status(SIE_STATUS_SUSPENDED, false, INTR_DEV_SUSPEND);
        self.idle = Some(at.saturating_add(36000));
        self.registers[SOF_RD] = u32::from(frame & FRAME_NUMBER as u16);
        self.edges |= INTR_DEV_SOF;
        if self.is_rp2350() {
            self.registers[SOF_TIMESTAMP_LAST] = timestamp(at);
        }
    }
    fn suspend(&mut self, _: u64) {
        self.idle = None;
        self.update_status(SIE_STATUS_SUSPENDED, true, INTR_DEV_SUSPEND);
    }
    fn resume(&mut self, at: u64) {
        self.idle = Some(at.saturating_add(36000));
        self.remote_wake = false;
        self.update_status(SIE_STATUS_SUSPENDED, false, INTR_DEV_SUSPEND);
        self.registers[SIE_STATUS] |= SIE_STATUS_RESUME;
    }
    fn can_skip_nak(&self, t: Token) -> bool {
        if matches!(self.variant, Silicon::Hung { .. }) || self.on_digital_pads() {
            return false;
        }
        if let Silicon::Early {
            e2,
            wedged,
            idle_until,
            ..
        } = self.variant
            && (wedged || idle_until.is_some() || e2 && self.registers[EP_ABORT] != 0)
        {
            return false;
        }
        self.pending.is_none() && matches!(self.decide(t), Decision::Reject(Answer::Nak, false))
    }
    fn token(&mut self, at: u64, t: Token) -> Answer {
        if self.on_digital_pads() {
            return Answer::Silent;
        }
        // A fresh SETUP supersedes an unfinished EP0 transaction. Already
        // completed buffers precede SETUP_REC and remain pending until W1C.
        self.cancel();
        if self.reset_busy(at) {
            return Answer::Silent;
        }
        if let Silicon::Early {
            e2: true,
            ref mut wedged,
            ..
        } = self.variant
            && (*wedged || self.registers[EP_ABORT] != 0)
            && t.ep < 16
            && u32::from(t.address) == self.registers[ADDR_ENDP] & ADDR_ENDP_ADDRESS
        {
            let index = t.ep * 2 + u8::from(t.kind != Kind::In);
            if *wedged || self.registers[EP_ABORT] & (1 << index) != 0 {
                *wedged = true;
                return Answer::Nak;
            }
        }
        if (1..16).contains(&t.ep)
            && !matches!(t.kind, Kind::Setup(..))
            && is_iso(self.endpoint(usize::from(t.ep) * 2 + usize::from(t.kind != Kind::In)))
        {
            let mut data = [0; 64];
            if let Kind::Out(_, p) = t.kind {
                let bytes = &mut data[..p.bytes().len()];
                bytes.copy_from_slice(p.bytes());
                self.iso(at, t.address, t.ep, bytes);
            } else if let Some(n) = self.iso(at, t.address, t.ep | 128, &mut data) {
                return Answer::Data(Pid::Data0, Packet::new(&data[..n]).unwrap());
            }
            return Answer::Silent;
        }
        if self.registers[LINESTATE_TUNING] & LINESTATE_TUNING_DEV_LS_WAKE_FIX != 0
            && self.pull_up()
        {
            self.update_status(SIE_STATUS_SUSPENDED, false, INTR_DEV_SUSPEND);
        }
        match self.decide(t) {
            Decision::Ignore => Answer::Silent,
            // Treat a repeated OUT PID as a lost ACK. Acknowledge the
            // duplicate without delivering bytes or moving the selector.
            Decision::Sequence => {
                self.error(t.ep, SIE_STATUS_DATA_SEQ_ERROR);
                Answer::Ack
            }
            Decision::Overflow => {
                self.error(t.ep, SIE_STATUS_RX_OVERFLOW);
                Answer::Silent
            }
            Decision::Reject(a, signal) => {
                if signal {
                    self.registers[EP_STATUS_STALL_NAK] |=
                        1 << (t.ep * 2 + u8::from(t.kind != Kind::In));
                }
                a
            }
            Decision::Accept(a, p) => {
                self.pending = Some(p);
                let watchdog = self.registers[DEV_SM_WATCHDOG];
                if watchdog & DEV_SM_WATCHDOG_ENABLE != 0 {
                    self.deadline = Some(
                        at.saturating_add(
                            u64::from(watchdog & DEV_SM_WATCHDOG_LIMIT)
                                .div_ceil(4)
                                .max(1),
                        ),
                    );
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
                self.registers[EP_STALL_ARM] = 0;
                self.select &= !3;
                self.registers[SIE_STATUS] |= SIE_STATUS_SETUP_REC;
            }
            Some(Pending::Buffer {
                index,
                second,
                control,
                half,
                packet,
            }) => {
                if index & 1 == 0 && !ack {
                    self.error(index / 2, SIE_STATUS_RX_TIMEOUT)
                } else {
                    let bytes = packet.bytes();
                    if index & 1 != 0 {
                        let base = data_offset(control, second);
                        self.ram[base..base + bytes.len()].copy_from_slice(bytes);
                    }
                    self.finish(index, second, control, half, bytes.len() as u16)
                }
            }
            None => {}
        }
    }
}
