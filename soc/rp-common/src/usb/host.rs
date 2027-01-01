//! RP2040 §4.1.2.9 and RP2350 §12.7.3.9. Time is absolute FS bit periods.
use super::{transfer::*, *};
use mimop::usb::link::{Peer, PeerState};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Port {
    pub(super) peer: Option<Peer>,
    pub(super) paired: bool,
    switched: bool,
    #[serde(skip)]
    pub(super) board: Option<Box<Controller>>,
    pub(super) e3: bool,
    pub(super) e4: bool,
    run: Run,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Run {
    lose_status: bool,
    debounce: Option<u64>,
    free: u64,
    frame: Option<u64>,
    idle: Option<u64>,
    reset: Option<u64>,
    start: Option<u64>,
    active: bool,
    command: u32,
    setup: bool,
    sync: bool,
    second: bool,
    retry_at: u64,
    retries: u32,
    polls: u32,
    wait: [u8; 16],
    flight: Option<Flight>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Flight {
    end: u64,
    slot: usize,
    address: u8,
    ep: u8,
    control: u32,
    half: u16,
    offset: usize,
    setup: bool,
    input: bool,
    low: bool,
    iso_data: Vec<u8>,
    answer: Answer,
    error: u32,
}
impl Controller {
    pub(super) fn hosting(&self) -> bool {
        self.registers[MAIN_CTRL] & HOST_ENABLED == HOST_ENABLED
    }
    fn read_ram(&self, i: usize) -> u32 {
        u32::from_le_bytes(self.ram[i..i + 4].try_into().unwrap())
    }
    fn frame_bits(&self) -> u64 {
        if self.registers[MAIN_CTRL] & MAIN_CTRL_SIM_TIMING != 0 {
            3000
        } else {
            12000
        }
    }
    fn power(&self) -> bool {
        let p = self.registers[USB_PWR];
        if p & USB_PWR_VBUS_EN_OVERRIDE_EN != 0 {
            p & USB_PWR_VBUS_EN != 0
        } else {
            self.registers[SIE_CTRL] & SIE_CTRL_VBUS_EN != 0
        }
    }
}
impl<const F: u64> Link<F> {
    /// Inject a lost clk_usb to clk_sys crossing at the next host event.
    pub fn lose_host_status(&mut self) {
        self.port.run.lose_status = true;
    }
    pub fn paired_host(&self) -> bool {
        self.port.paired
    }
    pub fn vbus_enabled(&self) -> bool {
        self.device.power()
    }
    pub fn peer_state(&self) -> Option<PeerState> {
        if self.external {
            return Some(PeerState {
                device: "board",
                address: (self.device.registers[ADDR_ENDP] & 127) as u8,
                configured: false,
                pending: usize::from(self.device.pending.is_some()),
                output: vec![],
                ports: vec![],
            });
        }
        self.port.peer.as_ref().map(Peer::state)
    }
    pub fn peer_input(&mut self, spec: &str, bytes: &[u8]) -> Result<(), String> {
        if self.external || self.port.paired {
            return Err("connector belongs to a USB pair".into());
        }
        if matches!(
            spec.split(':').next(),
            Some("input" | "connect" | "disconnect" | "sector" | "drain")
        ) {
            return Ok(self
                .port
                .peer
                .as_mut()
                .ok_or("no USB peer")?
                .inject(spec, bytes)?);
        }
        if !bytes.is_empty() {
            return Err("unexpected USB payload".into());
        }
        let switched = spec.strip_prefix("switched:");
        let spec = switched.unwrap_or(spec);
        let peer = if spec == "detach" {
            None
        } else {
            Some(spec.parse()?)
        };
        if self.port.run.flight.is_some() {
            self.device.registers[SIE_STATUS] |= SIE_STATUS_RX_TIMEOUT;
        }
        self.port.reset();
        self.cable = peer.is_some();
        self.port.switched = switched.is_some() && peer.is_some();
        self.port.peer = peer;
        Ok(())
    }
}
trait Target: UsbDevicePort {
    fn destination(&mut self, address: u8) -> Option<&mut dyn UsbDevicePort>;
}
impl Target for Peer {
    fn destination(&mut self, a: u8) -> Option<&mut dyn UsbDevicePort> {
        Peer::destination(self, a).map(|v| v as &mut dyn UsbDevicePort)
    }
}
impl Target for Controller {
    fn destination(&mut self, _: u8) -> Option<&mut dyn UsbDevicePort> {
        Some(self)
    }
}
fn target<'a>(
    peer: &'a mut Option<Peer>,
    board: &'a mut Option<Box<Controller>>,
) -> Option<&'a mut dyn Target> {
    if let Some(p) = peer {
        Some(p)
    } else {
        board.as_deref_mut().map(|b| b as &mut dyn Target)
    }
}
impl Port {
    pub(super) fn valid(&self, d: &Controller) -> bool {
        let r = &self.run;
        !(self.paired && self.peer.is_some())
            && self.peer.as_ref().is_none_or(UsbDevicePort::valid_port)
            && (!d.is_rp2350() || !(self.e3 || self.e4))
            && !(r.frame.is_some() && r.idle.is_some())
            && (r.reset.is_none()
                || (r.frame.is_none()
                    && r.idle.is_none()
                    && r.start.is_none()
                    && r.flight.is_none()))
            && r.retries <= 1023
            && r.command & !(SIE_CTRL_SEND_DATA | SIE_CTRL_RECEIVE_DATA | SIE_CTRL_PREAMBLE_EN) == 0
            && r.polls & !0xfffe == 0
            && (d.registers[SIE_STATUS] & SPEED != SPEED)
            && (d.hosting() && (self.peer.is_some() || self.paired) || *r == Run::default())
            && r.flight.as_ref().is_none_or(|f| {
                let speed = if f.low { Speed::Low } else { Speed::Full };
                f.slot < 16
                    && speed
                        .limit(endpoint_type(f.control))
                        .is_some_and(|max| usize::from(f.half & LENGTH) <= max)
                    && if is_iso(f.control) {
                        matches!(f.answer, Answer::Ack | Answer::Silent)
                            && f.iso_data.len() <= usize::from(f.half & LENGTH)
                            && (f.iso_data.is_empty() || f.input && f.answer == Answer::Ack)
                    } else {
                        f.iso_data.is_empty() && !(f.input && f.answer == Answer::Ack)
                    }
                    && f.address < 128
                    && f.ep < 16
                    && (!f.setup || f.slot == 0 && !f.input && f.half == 8)
                    && (f.error == 0
                        || matches!(
                            f.error,
                            SIE_STATUS_CRC_ERROR
                                | SIE_STATUS_RX_TIMEOUT
                                | SIE_STATUS_BIT_STUFF_ERROR
                                | SIE_STATUS_DATA_SEQ_ERROR
                        ))
                    && !matches!(f.answer,Answer::Data(..) if !f.input)
                    && f.offset <= 4096
                    && f.offset + (f.half & LENGTH) as usize <= 4096
                    && !matches!(f.answer,Answer::Data(_,p) if !p.valid())
                    && r.start.is_none()
            })
    }
    pub(super) fn reset(&mut self) {
        if let Some(f) = self.run.flight.take()
            && !is_iso(f.control)
            && let Some(p) =
                target(&mut self.peer, &mut self.board).and_then(|p| p.destination(f.address))
        {
            p.handshake(f.end, false)
        }
        self.run = Run::default();
    }
    pub(super) fn inject(&mut self, event: BusEvent, tuning: u32) -> Result<(), &'static str> {
        if event == BusEvent::Reset {
            self.command(SIE_CTRL_RESET_BUS);
            return Ok(());
        }
        let f = self
            .run
            .flight
            .as_mut()
            .ok_or("no pending USB transaction")?;
        f.error = match event {
            BusEvent::Timeout => SIE_STATUS_RX_TIMEOUT,
            BusEvent::Sequence => SIE_STATUS_DATA_SEQ_ERROR,
            BusEvent::Crc => SIE_STATUS_CRC_ERROR,
            BusEvent::BitStuff => {
                if f.error != SIE_STATUS_BIT_STUFF_ERROR
                    && tuning & LINESTATE_TUNING_SIE_RX_CHATTER_SE0_FIX == 0
                {
                    f.end += 8;
                }
                SIE_STATUS_BIT_STUFF_ERROR
            }
            _ => return Err("use host SIE controls"),
        };
        Ok(())
    }
    pub(super) fn read_status(&self, index: usize, value: u32) -> u32 {
        let r = &self.run;
        match index {
            NAK_POLL => value | (r.retries & 63) << 10 | (r.retries >> 6) << 28,
            SM_STATE => {
                if let Some(f) = &r.flight {
                    2 | (1 << 5) | (u32::from(f.input) << 8)
                } else {
                    u32::from(r.active)
                }
            }
            _ => value,
        }
    }
    pub(super) fn resetting(&self) -> bool {
        self.run.reset.is_some()
    }
    pub(super) fn command(&mut self, x: u32) {
        if x & SIE_CTRL_RESET_BUS != 0 {
            self.reset();
            self.run.reset = Some(0);
        } else if x & SIE_CTRL_STOP_TRANS != 0 {
            self.run.active = false;
            self.run.start = None;
        } else if x & SIE_CTRL_START_TRANS != 0
            && !self.run.active
            && self.run.reset.is_none()
            && self.run.flight.as_ref().is_none_or(|f| f.slot != 0)
        {
            self.run.retry_at = 0;
            self.run.retries = 0;
            self.run.active = true;
            self.run.command =
                x & (SIE_CTRL_SEND_DATA | SIE_CTRL_RECEIVE_DATA | SIE_CTRL_PREAMBLE_EN);
            self.run.sync = x & SIE_CTRL_SOF_SYNC != 0;
            self.run.second = false;
            self.run.setup = x & SIE_CTRL_SEND_SETUP != 0;
        }
    }
    pub(super) fn next(&self) -> Option<u64> {
        let r = &self.run;
        [
            r.debounce,
            r.frame,
            r.idle,
            r.reset,
            r.start,
            r.flight.as_ref().map(|f| f.end),
            self.peer
                .as_ref()
                .filter(|_| r.frame.is_some() || r.idle.is_some())
                .and_then(UsbDevicePort::next_event),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    pub(super) fn schedule(&mut self, d: &mut Controller, at: u64) {
        if self.paired && self.board.is_none() {
            return;
        }
        let sie = d.registers[SIE_CTRL];
        let speed = if d.hosting()
            && d.cable
            && d.clock
            && d.registers[MAIN_CTRL] & MAIN_CTRL_PHY_ISO == 0
            && d.registers[USB_MUXING] & (USB_MUXING_TO_PHY | USB_MUXING_USBPHY_AS_GPIO)
                == USB_MUXING_TO_PHY
            && sie & SIE_CTRL_DIRECT_EN == 0
            && !d.signal(
                USBPHY_DIRECT_OVERRIDE_RX_PD_OVERRIDE_EN,
                USBPHY_DIRECT_RX_PD,
                sie & SIE_CTRL_TRANSCEIVER_PD != 0,
            )
            && !d.signal(
                USBPHY_DIRECT_OVERRIDE_TX_PD_OVERRIDE_EN,
                USBPHY_DIRECT_TX_PD,
                sie & SIE_CTRL_TRANSCEIVER_PD != 0,
            )
            && (d.power()
                || (!self.switched && d.registers[USB_PWR] & USB_PWR_VBUS_EN_OVERRIDE_EN == 0)
                || d.vbus)
        {
            target(&mut self.peer, &mut self.board)
                .filter(|p| p.pull_up())
                .map_or(0, |p| {
                    let swapped = d.registers[USB_MUXING] & USB_MUXING_SWAP_DPDM != 0;
                    let low = (p.speed() == Speed::Low) ^ swapped;
                    match d.sample_lines(if low { 256 } else { 512 }) & 6 {
                        2 => 512,
                        4 => 256,
                        _ => 0,
                    }
                })
        } else {
            0
        };
        if d.registers[SIE_STATUS] & SPEED != speed
            && d.hosting()
            && d.cable
            && d.clock
            && d.registers[LINESTATE_TUNING] & LINESTATE_TUNING_LINESTATE_DELAY != 0
            && at < *self.run.debounce.get_or_insert(at + 1)
        {
            return;
        }
        self.run.debounce = None;
        if d.registers[SIE_STATUS] & SPEED != speed {
            d.registers[SIE_STATUS] =
                d.registers[SIE_STATUS] & !(SPEED | SIE_STATUS_SUSPENDED) | speed;
            d.edges |= INTR_HOST_CONN_DIS;
        }
        if speed == 0 {
            if self.run.flight.is_some() {
                d.registers[SIE_STATUS] |= SIE_STATUS_RX_TIMEOUT;
            }
            self.reset();
            return;
        }
        let p = target(&mut self.peer, &mut self.board).unwrap();
        let r = &mut self.run;
        if r.reset == Some(0) {
            p.bus_reset(at);
            r.reset = Some(at + 10 * d.frame_bits());
        }
        if r.reset.is_some() {
            return;
        }
        let enabled =
            sie & if speed == 256 {
                SIE_CTRL_KEEP_ALIVE_EN
            } else {
                SIE_CTRL_SOF_EN
            } != 0;
        if enabled {
            r.frame.get_or_insert(at + d.frame_bits());
            r.idle = None;
            if d.registers[SIE_STATUS] & SIE_STATUS_SUSPENDED != 0 {
                p.resume(at);
                d.registers[SIE_STATUS] &= !SIE_STATUS_SUSPENDED;
            }
        } else {
            r.frame = None;
            if d.registers[SIE_STATUS] & SIE_STATUS_SUSPENDED == 0 {
                r.idle.get_or_insert(at + 3 * d.frame_bits());
            } else if p.remote_wake() {
                d.registers[SIE_STATUS] |= SIE_STATUS_RESUME;
            }
        }
        if r.flight.is_some() {
            return;
        }
        r.polls &= d.registers[INT_EP_CTRL];
        let ready = r.active && !r.sync && (r.setup || r.ready(d, 0));
        if ready || r.polls != 0 {
            let earliest = if r.polls == 0 { r.retry_at } else { 0 };
            let next = (at + 1).max(r.free).max(earliest);
            r.start = Some(r.start.map_or(next, |t| t.min(next)));
        } else {
            r.start = None;
        }
    }
    pub(super) fn step(&mut self, d: &mut Controller, at: u64) {
        let Some(p) = target(&mut self.peer, &mut self.board) else {
            return;
        };
        let r = &mut self.run;
        p.service(at);
        if r.reset == Some(at) {
            r.reset = None;
            return;
        }
        if r.frame == Some(at) {
            let n = (d.registers[SOF_RD] + 1) & FRAME_NUMBER;
            d.registers[SOF_RD] = n;
            if !std::mem::take(&mut r.lose_status) {
                d.edges |= INTR_HOST_SOF;
            }
            if d.registers[SIE_STATUS] & SPEED == 512 && p.speed() != Speed::Low {
                p.sof(at, n as u16);
            }
            // Reserve SOF or low-speed keep-alive and the minimum interpacket gap.
            r.free = at
                + if d.registers[SIE_STATUS] & SPEED == 256 {
                    5 * 8
                } else {
                    35 + 2
                };
            if let Some(start) = &mut r.start {
                *start = (*start).max(r.free);
            }
            r.frame = Some(at + d.frame_bits());
            r.sync = false;
            for i in 1..16 {
                if d.registers[INT_EP_CTRL] & (1 << i) == 0 {
                    r.wait[i] = 0;
                } else if r.wait[i] > 0 {
                    r.wait[i] -= 1;
                } else {
                    r.polls |= 1 << i;
                    r.wait[i] = (d.read_ram(8 * i) >> 18) as u8;
                }
            }
        }
        if r.idle == Some(at) {
            r.idle = None;
            p.suspend(at);
            d.registers[SIE_STATUS] |= SIE_STATUS_SUSPENDED;
        }
        if r.flight.as_ref().is_some_and(|f| f.end == at) {
            let lost = std::mem::take(&mut r.lose_status);
            let before = d.registers[SIE_STATUS];
            self.finish(d, at);
            if lost {
                d.registers[SIE_STATUS] =
                    before | (d.registers[SIE_STATUS] & SIE_STATUS_ENDPOINT_ERROR);
            }
        } else if r.start == Some(at) {
            r.start = None;
            r.begin(d, p, at);
        }
    }
    fn finish(&mut self, d: &mut Controller, at: u64) {
        let r = &mut self.run;
        let f = r.flight.take().unwrap();
        r.free = at + if f.low { 16 } else { 2 };
        let mut err = f.error;
        let mut len = f.half & LENGTH;
        if let Answer::Data(pid, data) = f.answer {
            len = data.bytes().len() as u16;
            if (pid == Pid::Data1) != (f.half & PID != 0) {
                err = SIE_STATUS_DATA_SEQ_ERROR;
            }
            if len > f.half & LENGTH {
                err = SIE_STATUS_RX_OVERFLOW;
            }
            if err == 0 {
                d.ram[f.offset..f.offset + len as usize].copy_from_slice(data.bytes());
            }
        }
        if is_iso(f.control) {
            if f.input && err == 0 {
                len = f.iso_data.len() as u16;
                d.ram[f.offset..f.offset + f.iso_data.len()].copy_from_slice(&f.iso_data);
            }
        } else if let Some(p) = target(&mut self.peer, &mut self.board)
            .unwrap()
            .destination(f.address)
        {
            p.handshake(at, err == 0);
        }
        let off = 128 + 8 * f.slot;
        if err == 0 && f.answer == Answer::Stall {
            d.ram[off + 1] |= (STALL >> 8) as u8;
        }
        if f.slot == 0
            && matches!(
                endpoint_type(f.control),
                Endpoint::Interrupt | Endpoint::Isochronous
            )
            && (err != 0 || matches!(f.answer, Answer::Silent | Answer::Stall))
        {
            let index = off + 1 + 2 * usize::from(r.second && f.control & DOUBLE_BUFFERED != 0);
            d.ram[index] = (d.ram[index] & !(AVAILABLE >> 8) as u8) | (FULL >> 8) as u8;
        }
        if err == 0 && matches!(f.answer, Answer::Nak | Answer::Stall) {
            let enable = if f.answer == Answer::Nak {
                INT_NAK
            } else {
                INT_STALL
            };
            if f.control & enable != 0 {
                d.registers[EP_STATUS_STALL_NAK] |= 1 << (2 * f.slot);
            }
        }
        if err != 0 {
            d.error(f.ep, err);
        } else {
            match f.answer {
                Answer::Silent => d.error(f.ep, SIE_STATUS_RX_TIMEOUT),
                Answer::Stall => d.registers[SIE_STATUS] |= SIE_STATUS_STALL_REC,
                Answer::Nak => {
                    if f.slot != 0 {
                        return;
                    }
                    d.registers[SIE_STATUS] |= SIE_STATUS_NAK_REC;
                    let poll = d.registers[NAK_POLL];
                    if poll & NAK_POLL_STOP_EPX_ON_NAK != 0 {
                        d.registers[NAK_POLL] |= STOPPED;
                        r.active = false;
                    } else if r.active {
                        r.retries = (r.retries + 1).min(1023);
                        let delay = (poll >> if f.low { 0 } else { 16 }) & 1023;
                        r.retry_at = at + 12 * u64::from(delay);
                    }
                    return;
                }
                Answer::Ack | Answer::Data(..) => {
                    if !f.input && !is_iso(f.control) {
                        d.registers[SIE_STATUS] |= SIE_STATUS_ACK_REC;
                    }
                    if f.setup {
                        r.setup = false;
                        if r.command & (SIE_CTRL_RECEIVE_DATA | SIE_CTRL_SEND_DATA) != 0 {
                            return;
                        }
                    } else {
                        let short = d.is_rp2350() && f.input && len < f.half & LENGTH;
                        if short {
                            d.registers[SIE_STATUS] |= SIE_STATUS_RX_SHORT_PACKET;
                        }
                        let second = f.slot == 0
                            && r.second
                            && (self.e4 || f.control & DOUBLE_BUFFERED != 0);
                        let off = 128 + 8 * f.slot + 2 * usize::from(second);
                        let flags = if is_iso(f.control) { LAST } else { PID | LAST };
                        let value = f.half & flags | len | if f.input { FULL } else { 0 };
                        d.ram[off..off + 2].copy_from_slice(&value.to_le_bytes());
                        let bit = 1 << (f.slot * 2);
                        if f.control & INT_PER_BUFFER != 0
                            || second && f.control & INT_PER_DOUBLE_BUFFER != 0
                        {
                            let selected = second || f.slot != 0 && self.e3 && r.second;
                            if d.registers[BUFF_STATUS] & bit == 0 {
                                d.registers[BUFF_STATUS] |= bit;
                                if selected {
                                    d.registers[BUFF_CPU_SHOULD_HANDLE] |= bit;
                                }
                            } else if selected != (d.registers[BUFF_CPU_SHOULD_HANDLE] & bit != 0) {
                                d.queued |= bit;
                            }
                        }
                        if f.slot != 0 {
                            return;
                        }
                        r.second = !r.second;
                        if f.half & LAST == 0 && !(f.input && len == 0) {
                            if short {
                                r.active = false;
                            }
                            return;
                        }
                    }
                    d.registers[SIE_STATUS] |= SIE_STATUS_TRANS_COMPLETE;
                }
            }
        }
        if f.slot == 0 {
            r.active = false;
        }
    }
}
fn endpoint_type(control: u32) -> Endpoint {
    match (control >> 26) & 3 {
        0 => Endpoint::Control,
        1 => Endpoint::Isochronous,
        2 => Endpoint::Bulk,
        _ => Endpoint::Interrupt,
    }
}
impl Run {
    fn buffer(&self, d: &Controller, i: usize) -> (u32, u16, bool, bool) {
        let ctrl = d.read_ram(if i == 0 { 256 } else { 8 * i });
        let second = i == 0 && self.second && ctrl & DOUBLE_BUFFERED != 0;
        let half = (d.read_ram(128 + 8 * i) >> if second { 16 } else { 0 }) as u16;
        let input = if i == 0 {
            self.command & SIE_CTRL_RECEIVE_DATA != 0
        } else {
            d.registers[i] & ADDR_ENDP1_INTEP_DIR == 0
        };
        (ctrl, half, second, input)
    }
    fn ready(&self, d: &Controller, i: usize) -> bool {
        let (ctrl, h, _, input) = self.buffer(d, i);
        ctrl & EP_ENABLE != 0 && h & AVAILABLE != 0 && (h & FULL == 0) == input
    }
    fn begin(&mut self, d: &mut Controller, p: &mut dyn Target, at: u64) {
        let i =
            if self.active && !self.sync && at >= self.retry_at && (self.setup || self.ready(d, 0))
            {
                0
            } else {
                loop {
                    if self.polls == 0 {
                        return;
                    }
                    let n = self.polls.trailing_zeros() as usize;
                    self.polls &= !(1 << n);
                    if self.ready(d, n) {
                        break n;
                    }
                }
            };
        let setup = i == 0 && self.setup;
        let (control, half, second, input) = if setup {
            (0, 8, false, false)
        } else {
            self.buffer(d, i)
        };
        let stride = if is_iso(control) {
            128 << ((half >> 11) & 3)
        } else {
            64
        };
        let offset = (control as usize & BUFFER_ADDRESS) + stride * usize::from(second);
        let len = usize::from(half & LENGTH);
        let addr = d.registers[i];
        let address = (addr & 127) as u8;
        let ep = ((addr >> 16) & 15) as u8;
        let pre = if i == 0 {
            self.command & SIE_CTRL_PREAMBLE_EN != 0
        } else {
            addr & ADDR_ENDP1_INTEP_PREAMBLE != 0
        };
        let root_low = d.registers[SIE_STATUS] & SPEED == 256;
        let low = root_low || pre;
        let speed = if low { Speed::Low } else { Speed::Full };
        if offset + len > 4096
            || speed
                .limit(endpoint_type(control))
                .is_none_or(|max| len > max)
        {
            d.error(ep, SIE_STATUS_RX_OVERFLOW);
            if i == 0 {
                self.active = false;
            }
            return;
        }
        if self
            .frame
            .is_some_and(|t| t - at < if low { 157 * 8 + 40 + 16 } else { 605 + 2 })
        {
            if i == 0 {
                self.sync = true;
            }
            return;
        }
        let timeout =
            16 + u64::from(d.registers[LINESTATE_TUNING] & LINESTATE_TUNING_MULTI_HUB_FIX != 0);
        let mut iso_data = Vec::new();
        let (answer, end) = if is_iso(control) {
            // ISO has no handshake. Sample the packet once to know its wire length.
            let data = if input {
                iso_data.resize(len, 0);
                iso_data.as_mut_slice()
            } else {
                &mut d.ram[offset..offset + len]
            };
            let n = p
                .destination(address)
                .filter(|target| target.speed() == Speed::Full)
                .and_then(|target| target.iso(at, address, ep | if input { 128 } else { 0 }, data));
            if input && n.is_none() {
                iso_data.clear();
                (Answer::Silent, at + 35 + timeout)
            } else {
                iso_data.truncate(n.unwrap_or_default());
                let bytes = if input { iso_data.len() } else { len };
                (Answer::Ack, at + 72 + 8 * bytes as u64)
            }
        } else {
            let pid = if half & PID == 0 {
                Pid::Data0
            } else {
                Pid::Data1
            };
            let kind = if setup {
                Kind::Setup(Pid::Data0, d.ram[..8].try_into().unwrap())
            } else if input {
                Kind::In
            } else {
                Kind::Out(pid, Packet::new(&d.ram[offset..offset + len]).unwrap())
            };
            let token = Token { address, ep, kind };
            let answer = p
                .destination(address)
                .filter(|target| (target.speed() == Speed::Low) == low && !(root_low && pre))
                .map_or(Answer::Silent, |target| target.token(at, token));
            // USB 2.0 §§7.1.18–19, 8.4–5. Only packets sent by the host need PRE.
            let response = match answer {
                Answer::Silent => timeout,
                Answer::Data(_, data) => 2 + 35 + 8 * data.bytes().len() as u64 + 2 + 19,
                _ => 2 + 19,
            };
            let sent = 35 + if input { 0 } else { 2 + 35 + 8 * len as u64 };
            let preambles = if pre {
                1 + u64::from(!input || matches!(answer, Answer::Data(..)))
            } else {
                0
            };
            let end = at + (sent + response) * if low { 8 } else { 1 } + preambles * (16 + 4);
            (answer, end)
        };
        self.flight = Some(Flight {
            end,
            slot: i,
            ep,
            address,
            control,
            half,
            offset,
            setup,
            input,
            low,
            iso_data,
            answer,
            error: 0,
        });
        if self.idle.is_some() {
            self.idle = Some(end + 3 * d.frame_bits());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // RP2040 §4.1.2.9, RP2350 §12.7.3.9. The SIE cannot own two bus phases.
    #[test]
    fn reject_impossible_bus_phases() {
        let mut l = Link::<150>::default();
        l.peer_input("keyboard", &[]).unwrap();
        l.device.write(0x40, 3, WriteKind::Normal).unwrap();
        l.port.run.frame = Some(12000);
        assert!(l.port.valid(&l.device));
        l.port.run.idle = Some(36000);
        assert!(!l.port.valid(&l.device));
        l.port.run.idle = None;
        l.port.run.reset = Some(120000);
        assert!(!l.port.valid(&l.device));
        l.port.run.frame = None;
        assert!(l.port.valid(&l.device));
    }
}
