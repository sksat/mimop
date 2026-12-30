use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum WireEvent {
    Ck(Tick, bool, bool),
    De(Tick, bool),
    Drive(Tick, u16),
    Tx(Tick, bool),
    Release(Tick),
    Collision(Tick),
    Break { at: Tick, low: u64 },
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
enum Action {
    Start(u16, u64),
    Break(u64),
    Detect,
    Nack,
    Guard,
    Edge(bool, bool, u32, bool),
    Tx(bool),
    Ready,
    Disable,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Timing {
    pub break_active: bool,
    pub guard: bool,
    pub retry: Option<u16>,
    retries: u8,
    nack: bool,
    block: u8,
    tx: Option<bool>,
    ck: Option<bool>,
    reply: Option<u16>,
    received: Option<u16>,
    #[serde(skip)]
    peer: Option<fn(Tick, bool) -> bool>,
    driver: bool,
    waiting: bool,
    pending: VecDeque<(Tick, Action)>,
    pub timeout: Option<Tick>,
    #[serde(skip)]
    trace: Option<Vec<WireEvent>>,
}
impl Timing {
    pub fn valid(&self, now: Tick) -> bool {
        self.timeout.is_none_or(|t| t >= now)
            && self.pending.iter().map(|e| e.0).is_sorted()
            && self.pending.front().is_none_or(|e| e.0 >= now)
            && self.retries <= 7
    }
    fn schedule(&mut self, t: Tick, event: Action) {
        let i = self.pending.partition_point(|(at, _)| *at <= t);
        self.pending.insert(i, (t, event));
    }
    pub fn delay(&mut self, dt: u64) {
        for t in self
            .timeout
            .iter_mut()
            .chain(self.pending.iter_mut().map(|v| &mut v.0))
        {
            t.0 = t.0.saturating_add(dt);
        }
    }
}
impl<I: UsartV2Instance> UsartV2<I> {
    pub(super) fn driver_level(&self) -> bool {
        self.timing.as_ref().is_some_and(|w| w.driver) ^ (self.regs[2] & bit::CR3_DEP != 0)
    }
    fn driver(&mut self, t: Tick, on: bool) {
        self.timing().driver = on;
        self.emit(WireEvent::De(t, self.driver_level()));
    }
    fn samples(&self, shift: u32) -> u64 {
        self.bit_ticks(
            ((self.regs[0] >> shift) & 31) as u64,
            if self.regs[0] & bit::CR1_OVER8 != 0 {
                8
            } else {
                16
            },
        )
    }
    pub(super) fn wait_driver(&mut self, t: Tick) -> bool {
        if self.timing().driver {
            self.timing()
                .pending
                .retain(|v| !matches!(v.1, Action::Disable));
            return self.timing().waiting;
        }
        if self.duration().is_none() {
            return true;
        }
        self.driver(t, true);
        let n = self.samples(21);
        if n == 0 {
            return false;
        }
        self.timing().waiting = true;
        self.timing()
            .schedule(Tick(t.0.saturating_add(n)), Action::Ready);
        true
    }
    pub(super) fn stop_driver(&mut self, t: Tick) {
        let n = self.samples(16);
        if n == 0 {
            self.driver(t, false);
        } else {
            self.timing()
                .schedule(Tick(t.0.saturating_add(n)), Action::Disable);
        }
    }
    pub fn nack_at(&mut self, t: Tick) {
        let at = t.max(self.now);
        self.timing().schedule(at, Action::Nack);
    }
    pub(super) fn card_byte(&mut self) {
        let len = (self.regs[5] >> 24) as u8;
        if len != 0 {
            let w = self.timing();
            w.block = w.block.saturating_add(1);
            if w.block >= len {
                w.block = 0;
                self.regs[7] |= bit::ISR_EOBF;
            }
        }
    }
    fn card_end(&mut self, t: Tick, data: u16) {
        let limit = ((self.regs[2] >> 17) & 7) as u8;
        let w = self.timing();
        if std::mem::take(&mut w.nack) && w.retries < limit {
            w.retries += 1;
            w.retry = Some(data);
        } else {
            w.retries = 0;
            self.regs[7] |= bit::ISR_TCBGT;
        }
        let delay = self.bit_ticks((self.regs[4] >> 8) as u64, 1);
        if delay > 0 {
            self.timing().guard = true;
            self.timing()
                .schedule(Tick(t.0.saturating_add(delay)), Action::Guard);
        }
    }
    pub fn clock_reply(&mut self, data: u16) {
        self.timing().reply = Some(data);
    }
    /// Called once per sampling edge. Reconnect after restoring a snapshot.
    pub fn clock_peer(&mut self, peer: fn(Tick, bool) -> bool) {
        self.timing().peer = Some(peer);
    }
    pub fn clock_level(&self) -> Option<bool> {
        (self.tx_enabled() && self.regs[1] & bit::CR2_CLKEN != 0).then(|| {
            self.timing
                .as_ref()
                .and_then(|w| w.ck)
                .unwrap_or(self.regs[1] & bit::CR2_CPOL != 0)
        })
    }
    fn clock_edges(&mut self, t: Tick, word: u16) {
        let b = self.regs[1];
        let width = self.rx_word_mask().count_ones();
        let count = width - u32::from(b & bit::CR2_LBCL == 0);
        let idle = b & bit::CR2_CPOL != 0;
        let phase = b & bit::CR2_CPHA != 0;
        let w = self.timing();
        w.received = w.reply.take().or_else(|| w.peer.map(|_| 0));
        for i in 0..count * 2 {
            let trailing = i & 1 != 0;
            let edge = Tick(t.0.saturating_add(self.bit_ticks((3 + i) as u64, 2)));
            self.timing().schedule(
                edge,
                Action::Edge(
                    idle ^ !trailing,
                    phase == trailing,
                    i / 2,
                    word & (1 << (i / 2)) != 0,
                ),
            );
        }
    }
    /// The optional pad observer sees the start, data and stop slots.
    pub fn tx_level(&self) -> Option<bool> {
        self.timing.as_ref()?.tx
    }
    fn tx_edge(&mut self, t: Tick, high: bool) {
        self.timing().tx = Some(high);
        self.emit(WireEvent::Tx(t, high));
    }
    fn trace_word(&mut self, at: Tick, word: u16) {
        if !self.timing.as_ref().is_some_and(|w| w.trace.is_some()) {
            return;
        }
        let start = self.regs[1] & bit::CR2_TXINV != 0;
        self.tx_edge(at, start);
        let bits = self.rx_word_mask().count_ones();
        let mut previous = start;
        for slot in 0..=bits {
            let level = if slot == bits {
                !start
            } else {
                word & (1 << slot) != 0
            };
            if level != previous {
                let tick = Tick(at.0.saturating_add(self.bit_ticks(u64::from(slot + 1), 1)));
                self.timing().schedule(tick, Action::Tx(level));
                previous = level;
            }
        }
    }
    pub(super) fn drive_word(&mut self, at: Tick, data: u16) {
        let word = self.encode_word(data);
        if self.regs[1] & bit::CR2_CLKEN != 0 && self.regs[2] & bit::CR3_SCEN == 0 {
            self.clock_edges(at, word);
        }
        self.emit(WireEvent::Drive(at, word));
        if self.regs[2] & bit::CR3_IREN == 0 {
            self.trace_word(at, word);
        }
        if self.single_wire()
            && let Some(r) = self.rx_shift.as_mut()
            && r.end > at
        {
            r.data &= word;
            r.errors |= bit::ISR_NE as u8;
            self.emit(WireEvent::Collision(at));
        }
    }
    pub(super) fn release_word(&mut self, t: Tick, data: u16) {
        if self.regs[2] & bit::CR3_SCEN != 0 {
            self.card_end(t, data);
        }
        if let Some(data) = self.timing.as_mut().and_then(|w| w.received.take())
            && self.enabled_rx()
        {
            self.deliver(data, 0);
        }
        if let Some(w) = self.timing.as_mut() {
            w.tx = None;
        }
        self.emit(WireEvent::Release(t));
        if self.regs[2] & bit::CR3_HDSEL != 0 && self.enabled_rx() && self.rx_shift.is_none() {
            self.deliver(self.encode_word(data), 0);
        }
    }
    pub(super) fn abort_wire(&mut self, t: Tick) {
        self.timing().pending.retain(|v| {
            !matches!(
                v.1,
                Action::Ready | Action::Disable | Action::Guard | Action::Edge(..) | Action::Tx(_)
            )
        });
        let w = self.timing();
        w.break_active = false;
        w.ck = None;
        w.received = None;
        w.nack = false;
        w.retry = None;
        w.guard = false;
        w.retries = 0;
        w.waiting = false;
        if self.timing().driver {
            self.driver(t, false);
        }
        if let Some(w) = self.timing.as_mut() {
            w.tx = None;
        }
        self.emit(WireEvent::Release(t));
    }
    pub(super) fn collision(&mut self, t: Tick) {
        self.emit(WireEvent::Collision(t));
    }
    fn timing(&mut self) -> &mut Timing {
        self.timing.get_or_insert_with(Default::default)
    }
    /// Enable slot deadlines and collect transitions until drained by the host.
    pub fn observe_wire(&mut self) {
        self.timing().trace.get_or_insert_with(Vec::new);
    }
    pub fn take_wire_events(&mut self) -> Vec<WireEvent> {
        self.timing
            .as_mut()
            .and_then(|w| w.trace.as_mut())
            .map(std::mem::take)
            .unwrap_or_default()
    }
    fn emit(&mut self, event: WireEvent) {
        if let Some(v) = self.timing.as_mut().and_then(|w| w.trace.as_mut()) {
            v.push(event);
        }
    }
    pub(super) fn timed_due(&self) -> Option<Tick> {
        let w = self.timing.as_ref()?;
        w.pending
            .front()
            .map(|v| v.0)
            .into_iter()
            .chain(w.timeout)
            .min()
    }
    pub fn push_break(&mut self, at: Tick, low: u64) {
        let t = at.max(self.now);
        self.timing().schedule(t, Action::Break(low));
    }
    /// Sender period in host ticks, independent of BRR.
    pub fn push_timed_rx(&mut self, data: u16, period: u64, at: Tick) {
        let t = at.max(self.now);
        self.timing().schedule(t, Action::Start(data, period));
    }
    fn bit_ticks(&self, n: u64, d: u64) -> u64 {
        let Some((num, den)) = self.frame_ratio() else {
            return 0;
        };
        let slots = 2 * (1 + self.rx_word_mask().count_ones() as u64)
            + [2, 1, 4, 3][(self.r(reg::CR2) >> 12 & 3) as usize];
        let mut id = self.id;
        id.end_burst(false);
        id.frame_delay((num / slots).saturating_mul(n), den / 2 * d, false)
    }
    pub(super) fn end_break(&mut self, t: Tick) {
        if self
            .timing
            .as_mut()
            .is_some_and(|w| std::mem::take(&mut w.break_active))
        {
            self.regs[7] &= !bit::ISR_SBKF;
            self.timing().tx = None;
            self.emit(WireEvent::Release(t));
        }
    }
    pub(super) fn start_break(&mut self, at: Tick) -> bool {
        if self.regs[7] & bit::ISR_SBKF == 0 {
            return false;
        }
        let low = self.bit_ticks(
            if self.regs[1] & bit::CR2_LINEN != 0 {
                13
            } else {
                self.rx_word_mask().count_ones() as u64 + 2
            },
            1,
        );
        if low == 0 {
            return false;
        }
        self.timing().break_active = true;
        if self.timing().trace.is_some() {
            self.tx_edge(at, false);
        }
        self.emit(WireEvent::Break { at, low });
        self.shift = Some(Shift {
            data: None,
            end: Tick(at.0.saturating_add(low)),
        });
        true
    }
    pub(super) fn arm_timeout(&mut self) {
        if self.regs[1] & bit::CR2_RTOEN != 0 {
            let duration = self.bit_ticks((self.regs[5] & 0xffffff) as u64, 1);
            self.timing().timeout = Some(Tick(self.now.0.saturating_add(duration)));
        }
    }
    pub(super) fn service_timing(&mut self, t: Tick) {
        let Some(w) = self.timing.as_mut() else {
            return;
        };
        if w.timeout == Some(t) {
            w.timeout = None;
            if self.enabled_rx() && self.regs[1] & bit::CR2_RTOEN != 0 {
                self.regs[7] |= bit::ISR_RTOF;
            }
        }
        while self.timing().pending.front().is_some_and(|v| v.0 == t) {
            match self.timing().pending.pop_front().unwrap().1 {
                Action::Tx(level) => self.tx_edge(t, level),
                Action::Edge(level, sample, i, tx) => {
                    self.timing().ck = Some(level);
                    if sample
                        && i < 9
                        && let Some(peer) = self.timing().peer
                        && peer(t, tx)
                    {
                        *self.timing().received.get_or_insert(0) |= 1 << i;
                    }
                    self.emit(WireEvent::Ck(t, level, sample));
                }
                Action::Nack
                    if self.regs[2] & 0x30 == 0x30
                        && self.shift.is_some_and(|s| {
                            s.data.is_some() && s.end.0 - t.0 <= self.bit_ticks(3, 2)
                        }) =>
                {
                    self.timing().nack = true;
                    self.regs[7] |= bit::ISR_FE;
                }
                Action::Guard => {
                    self.timing().guard = false;
                    self.start(t);
                    if self.shift.is_none() && self.tx_fifo.is_empty() {
                        self.regs[7] |= bit::ISR_TC;
                    }
                }
                Action::Ready => {
                    self.timing().waiting = false;
                    self.start(t);
                }
                Action::Disable => self.driver(t, false),
                Action::Break(low) if self.enabled_rx() && self.regs[1] & bit::CR2_LINEN != 0 => {
                    let threshold = self.bit_ticks(10 + ((self.regs[1] >> 5) & 1) as u64, 1);
                    if threshold != 0 && low >= threshold {
                        self.timing()
                            .schedule(Tick(t.0.saturating_add(threshold)), Action::Detect);
                    }
                }
                Action::Detect if self.enabled_rx() => self.regs[7] |= bit::ISR_LBDF,
                Action::Start(data, period) if self.enabled_rx() => {
                    if self.regs[1] & bit::CR2_ABREN != 0
                        && self.regs[7] & bit::ISR_ABRF == 0
                        && !self.learn_rate(data, period)
                    {
                        self.regs[7] |= bit::ISR_ABRE;
                        continue;
                    }
                    self.push_rx(data, t);
                }
                _ => {}
            }
        }
    }
    fn learn_rate(&mut self, data: u16, period: u64) -> bool {
        let valid = match self.regs[1] >> 21 & 3 {
            0 => data & 1 != 0,
            1 => data & 3 == 1,
            2 => data == 0x7f,
            _ => data == 0x55,
        };
        let over = self.regs[0] & bit::CR1_OVER8 != 0;
        if !valid || period == 0 {
            return false;
        }
        let mut lo = if over { 8 } else { 16 };
        let mut hi = if over { 32767 } else { 65535 };
        let encode = |v| if over { (v & !7) * 2 + (v & 7) } else { v };
        let old = self.regs[3];
        self.regs[3] = encode(hi);
        if self.bit_ticks(1, 1) < period {
            self.regs[3] = old;
            return false;
        }
        self.regs[3] = encode(lo);
        if self.bit_ticks(1, 1) > period {
            self.regs[3] = old;
            return false;
        }
        while lo < hi {
            let mid = (lo + hi) / 2;
            self.regs[3] = encode(mid);
            if self.bit_ticks(1, 1) < period {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        self.regs[3] = encode(lo);
        self.regs[7] = (self.regs[7] & !bit::ISR_ABRE) | bit::ISR_ABRF;
        true
    }
}
