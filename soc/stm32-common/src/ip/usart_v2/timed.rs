use super::*;
pub use crate::ip::serial::WireEvent;
use crate::ip::serial::{Action, Timing};
impl<I: UsartV2Instance> UsartV2<I> {
    pub(super) fn driver_level(&self) -> bool {
        self.timing.as_ref().is_some_and(|w| w.driver) ^ (self.regs[2] & bit::CR3_DEP != 0)
    }
    fn driver(&mut self, t: Tick, on: bool) {
        self.timing().driver = on;
        self.emit(WireEvent::De(t, self.driver_level()));
    }
    fn samples(&self, shift: u32) -> u64 {
        let count = u64::from((self.regs[0] >> shift) & 31);
        if self.cap().lp {
            let p = (self.r(reg::BRR) >> 11).max(1);
            return self.kernel_ticks(1 + count * u64::from(p));
        }
        self.bit_ticks(
            count,
            if self.regs[0] & bit::CR1_OVER8 != 0 {
                8
            } else {
                16
            },
        )
    }
    pub(super) fn wait_driver(&mut self, t: Tick) -> bool {
        if self.timing().driver {
            let wire = self.timing();
            return wire.waiting || wire.pending.iter().any(|v| matches!(v.1, Action::Disable));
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
        let len = (self.regs[5] >> 24) as u16 + 4;
        let w = self.timing();
        w.block = w.block.saturating_add(1);
        if w.block == len {
            self.regs[7] |= bit::ISR_EOBF;
        }
    }
    fn card_end(&mut self, t: Tick, data: u16) {
        let queued = !self.tx_fifo.is_empty();
        let limit = ((self.regs[2] >> 17) & 7) as u8;
        let w = self.timing();
        w.block = 0;
        if std::mem::take(&mut w.nack) {
            if w.retries >= limit {
                w.retries = 0;
                w.card_failed = queued;
                self.regs[7] |= bit::ISR_FE | bit::ISR_TC;
                return;
            }
            w.retries += 1;
            w.retry = Some(data);
        } else {
            w.retries = 0;
            if self.cap().cr3 & bit::CR3_TCBGTIE != 0 {
                self.regs[7] |= bit::ISR_TCBGT;
            }
            self.arm_timeout();
        }
        let delay = if self.regs[1] >> 12 & 3 == 3 && self.timing().retry.is_some() {
            self.bit_ticks(2, 1)
        } else {
            self.bit_ticks((self.regs[4] >> 8) as u64, 1)
        };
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
        if self.regs[2] & bit::CR3_SCEN != 0 {
            let w = self.timing.as_ref()?;
            return w
                .pending
                .iter()
                .any(|e| matches!(e.1, Action::CardClock(_)))
                .then_some(w.ck.unwrap_or(false));
        }
        (self.tx_enabled() && self.regs[1] & bit::CR2_CLKEN != 0).then(|| {
            self.timing
                .as_ref()
                .and_then(|w| w.ck)
                .unwrap_or(self.regs[1] & bit::CR2_CPOL != 0)
        })
    }
    /// The optional pad observer sees the start, data and stop slots.
    pub fn tx_level(&self) -> Option<bool> {
        self.timing.as_ref()?.tx
    }
    /// Read the current slot without enabling a trace or adding CPU deadlines.
    pub fn tx_pad_at(&self, at: Tick) -> Option<bool> {
        if self.timing.as_ref().is_some_and(|w| w.pulling_low) {
            return Some(false);
        }
        if !self.tx_enabled() {
            return None;
        }
        if self.regs[1] & bit::CR2_SLVEN != 0 {
            return self.slave_pad(false);
        }
        if self.timing.as_ref().is_some_and(|w| w.break_active) {
            return Some(false);
        }
        let ir = self.regs[2] & bit::CR3_IREN != 0;
        let inverted = self.regs[1] & bit::CR2_TXINV != 0;
        let idle = !ir && !inverted;
        let Some(Shift {
            data: Some(data),
            end,
        }) = self.shift
        else {
            return Some(idle);
        };
        let elapsed = self.duration()?.saturating_sub(end.0.saturating_sub(at.0));
        let width = self.rx_word_mask().count_ones();
        let Some(slot) = (0..=width).find(|&i| elapsed < self.bit_ticks(u64::from(i + 1), 1))
        else {
            return Some(idle);
        };
        let level = if slot == 0 {
            inverted
        } else {
            self.encode_word(data) & (1 << (slot - 1)) != 0
        };
        if ir {
            let pulse = if self.regs[2] & bit::CR3_IRLP != 0 {
                self.kernel_ticks(3 * u64::from(self.regs[4] & 255))
            } else {
                self.bit_ticks(3, 16)
            };
            return Some(
                !level && elapsed.saturating_sub(self.bit_ticks(u64::from(slot), 1)) < pulse,
            );
        }
        Some(level)
    }
    fn tx_edge(&mut self, t: Tick, high: bool) {
        self.timing().tx = Some(high);
        self.emit(WireEvent::Tx(t, high));
    }
    pub(super) fn drive_word(&mut self, at: Tick, data: u16) {
        let word = self.encode_word(data);
        let clock = self.regs[1] & bit::CR2_CLKEN != 0 && self.regs[2] & bit::CR3_SCEN == 0;
        self.emit(WireEvent::Drive(at, word));
        let readback =
            self.regs[2] & bit::CR3_HDSEL != 0 && self.enabled_rx() && self.rx_shift.is_none();
        if readback || clock || self.timing.as_ref().is_some_and(|w| w.trace.is_some()) {
            let pulse = (self.regs[2] & bit::CR3_IREN != 0).then(|| {
                if self.regs[2] & bit::CR3_IRLP != 0 {
                    self.kernel_ticks(3 * u64::from(self.regs[4] & 255))
                } else {
                    self.bit_ticks(3, 16)
                }
            });
            let mut w = self.timing.take().unwrap_or_default();
            w.readback = readback;
            w.edges(
                at,
                word,
                self.rx_word_mask().count_ones(),
                self.regs[1],
                clock,
                pulse,
                |n, d| self.bit_ticks(n, d),
            );
            self.timing = Some(w);
            self.readback_edge(at);
        }
        if self.single_wire()
            && let Some(r) = self.rx_shift.as_ref()
            && r.end > at
        {
            let local = crate::ip::serial::overlap(
                word,
                Tick(at.0.saturating_add(self.duration().unwrap_or_default())),
                r.end,
                self.bit_ticks(1, 1),
                self.rx_word_mask().count_ones(),
            );
            let r = self.rx_shift.as_mut().unwrap();
            r.data &= local;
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
        if let Some(w) = &mut self.timing {
            w.readback = false;
        }
    }
    pub(super) fn abort_wire(&mut self, t: Tick) {
        self.timing().pending.retain(|v| {
            !matches!(
                v.1,
                Action::CardSample(_)
                    | Action::CardReady
                    | Action::Ready
                    | Action::Disable
                    | Action::Guard
                    | Action::Edge(..)
                    | Action::Tx(_)
            )
        });
        let w = self.timing();
        w.break_active = false;
        w.ck = None;
        w.received = None;
        w.nack = false;
        w.retry = None;
        w.guard = false;
        w.card_failed = false;
        w.card_ready = false;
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
    pub(super) fn timing(&mut self) -> &mut Timing {
        self.timing.get_or_insert_with(Default::default)
    }
    /// Enable slot deadlines and collect transitions until drained by the host.
    fn kernel_ticks(&self, n: u64) -> u64 {
        let (cpu, kernel) = self.kernel_ratio.unwrap_or((self.apb, 1));
        self.id.cpu_ticks(
            (n * self.prescaler() * u64::from(cpu))
                .checked_div(u64::from(kernel))
                .unwrap_or(0),
        )
    }
    pub(super) fn update_card_clock(&mut self) {
        let half = if self.clock_enabled
            && self.regs[0] & bit::CR1_UE != 0
            && self.regs[2] & bit::CR3_SCEN != 0
            && self.regs[1] & bit::CR2_CLKEN != 0
        {
            self.kernel_ticks(u64::from(self.regs[4] & 31))
        } else {
            0
        };
        if half == 0 && self.timing.is_none() {
            return;
        }
        let now = self.now;
        self.timing().card_clock(now, half);
    }
    pub fn observe_wire(&mut self) {
        self.timing().trace.get_or_insert_with(Vec::new);
        self.update_card_clock();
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
    /// Supply a transition on the selected physical receive pad.
    pub fn rx_pad(&mut self, high: bool, at: Tick) {
        self.sync(at);
        let high = if self.regs[2] & bit::CR3_HDSEL != 0 {
            let w = self.timing();
            w.peer_low = !high;
            high && w.tx != Some(false)
        } else {
            high
        };
        self.sample_pad(high, at);
    }
    fn readback_edge(&mut self, at: Tick) {
        let w = self.timing();
        if w.readback {
            let high = !w.peer_low && w.tx != Some(false);
            self.sample_pad(high, at);
        }
    }
    fn sample_pad(&mut self, high: bool, at: Tick) {
        if self.regs[2] & bit::CR3_SCEN != 0 {
            if self.timing().pulling_low {
                return;
            }
            if self.shift.is_some_and(|s| s.data.is_some()) {
                self.timing().card_low = !high;
                return;
            }
        }
        if !self.enabled_rx() {
            return;
        }
        let (a, b, c) = (self.regs[0], self.regs[1], self.regs[2]);
        if b & bit::CR2_CLKEN != 0 && c & bit::CR3_SCEN == 0 {
            self.timing().clock_rx = Some(high);
            return;
        }
        if b & bit::CR2_SLVEN != 0 {
            return;
        }
        let period = self.bit_ticks(1, 1);
        let width = self.rx_word_mask().count_ones() as u8;
        if c & bit::CR3_IREN != 0 {
            if self.shift.is_none() {
                let psc = self.kernel_ticks(u64::from(self.regs[4] & 255));
                self.timing().ir_edge(at, high, psc, period, width);
            }
            return;
        }
        let lin = if b & bit::CR2_LINEN != 0 {
            10 + u64::from(b >> 5 & 1)
        } else {
            0
        };

        let high = high ^ (b & (1 << 16) != 0);
        if b & bit::CR2_ABREN != 0
            && self.regs[7] & (bit::ISR_ABRF | bit::ISR_ABRE) == 0
            && self.baud_edge(at, high, width)
        {
            return;
        }
        let mut w = self.timing.take().unwrap_or_default();
        w.rx_edge(
            at,
            high,
            width,
            a & bit::CR1_OVER8 != 0,
            c & bit::CR3_ONEBIT != 0,
            lin,
            if self.cap().lp && b >> 12 & 3 == 2 {
                2
            } else if c & bit::CR3_SCEN != 0 {
                (b >> 12 & 3) as u8
            } else {
                0
            },
            |n, d| self.bit_ticks(n, d),
        );
        self.timing = Some(w);
    }
    /// Sender period in host ticks, independent of BRR.
    pub fn push_timed_rx(&mut self, data: u16, period: u64, at: Tick) {
        let t = at.max(self.now);
        self.timing().schedule(t, Action::Start(data, period));
    }
    pub(super) fn bit_ticks(&self, n: u64, d: u64) -> u64 {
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
            let half = if self.regs[2] & bit::CR3_SCEN != 0 && self.regs[1] >> 12 & 3 == 1 {
                self.bit_ticks(1, 2)
            } else {
                0
            };
            self.timing().timeout_start = Tick(self.now.0.saturating_sub(half));
            self.update_timeout();
        }
    }
    pub(super) fn update_timeout(&mut self) {
        let duration = self.bit_ticks((self.regs[5] & 0xffffff) as u64, 1);
        let start = self.timing().timeout_start;
        self.timing().timeout = Some(Tick(start.0.saturating_add(duration)).max(self.now));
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
                Action::CardClock(half) => self.timing().toggle_card(t, half),
                Action::Tx(level) => {
                    self.tx_edge(t, level);
                    self.readback_edge(t);
                }
                Action::Edge(level, sample, i, tx) => {
                    self.timing().clock_edge(t, level, sample, i, tx);
                }
                Action::CardSample(last) => {
                    if self.timing().vote_nack(last) && self.shift.is_some_and(|s| s.data.is_some())
                    {
                        self.timing().schedule(t, Action::Nack);
                    }
                }
                Action::CardDrive(low) => {
                    self.timing().pulling_low = low;
                    self.timing().emit(WireEvent::Tx(t, !low));
                }
                Action::Nack
                    if self.regs[2] & 0x30 == 0x30
                        && self.shift.is_some_and(|s| {
                            s.data.is_some() && s.end.0 - t.0 <= self.bit_ticks(3, 2)
                        }) =>
                {
                    self.timing().nack = true;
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
                Action::Disable => {
                    self.driver(t, false);
                    self.start(t);
                }
                Action::Break(low) if self.enabled_rx() && self.regs[1] & bit::CR2_LINEN != 0 => {
                    let threshold = self.bit_ticks(10 + ((self.regs[1] >> 5) & 1) as u64, 1);
                    if threshold != 0 && low >= threshold {
                        self.timing()
                            .schedule(Tick(t.0.saturating_add(threshold)), Action::Detect);
                    }
                }
                Action::Detect if self.enabled_rx() => self.regs[7] |= bit::ISR_LBDF,
                Action::IrPulse(period, width) => self.timing().ir_pulse(t, period, width),
                Action::IrIdle => self.timing().ir_idle(),
                Action::PadStart if self.enabled_rx() => {
                    self.idle_due = None;
                    self.timing().timeout = None;
                    self.timing().pad_busy = true;
                    self.wake_on(bit::WUS_START);
                }
                Action::PadBreak if self.enabled_rx() && self.regs[1] & bit::CR2_LINEN != 0 => {
                    self.regs[7] |= bit::ISR_LBDF
                }
                Action::CardReady => {
                    self.timing().card_ready = true;
                    self.timing().guard = false;
                    self.start(t);
                }
                Action::CardCheck => {
                    let (data, errors) = self.timing().card_word();
                    if self.regs[2] & 0x30 == 0x30 && self.regs[1] >> 12 & 3 == 3 {
                        let limit = ((self.regs[2] >> 17) & 7) as u8;
                        if self.decode_word(data, errors).1 & bit::ISR_PE as u8 != 0
                            && self.timing().rx_retries < limit
                        {
                            self.timing().rx_retries += 1;
                            let period = self.bit_ticks(1, 1);
                            self.timing().schedule(t, Action::CardDrive(true));
                            self.timing().schedule(
                                Tick(t.0.saturating_add(period)),
                                Action::CardDrive(false),
                            );
                            self.timing().rejected = true;
                            continue;
                        }
                        self.timing().rx_retries = 0;
                    }
                }
                a @ (Action::Sample(..) | Action::CardEnd) => {
                    if let Some((data, errors)) = self.timing().vote(a) {
                        self.timing().pad_busy = false;
                        if !self.enabled_rx() {
                            continue;
                        }
                        let mut errors = errors;
                        if self.timing().baud_start.take().is_some() {
                            let valid = match self.regs[1] >> 21 & 3 {
                                0 => data & 1 != 0,
                                1 => data & 3 == 1,
                                2 => data == 0x7f && self.timing().baud_edges == 3,
                                _ => data == 0x55 && self.timing().baud_edges == 9,
                            };
                            self.regs[7] |= bit::ISR_ABRF;
                            if !valid || errors != 0 || self.timing().baud_bad {
                                self.regs[7] |= bit::ISR_ABRE;
                                errors |= bit::ISR_FE as u8;
                            }
                        }
                        let data = if self.regs[1] & (1 << 16) != 0 {
                            data ^ self.rx_word_mask()
                        } else {
                            data
                        };
                        if self.regs[2] & bit::CR3_HDSEL != 0
                            && let Some(tx) = self.shift.and_then(|s| s.data)
                        {
                            if self.encode_word(tx) != data {
                                self.collision(t);
                            }
                        }
                        self.deliver(data, errors);
                        self.idle_due = self.duration().map(|d| Tick(t.0.saturating_add(d)));
                    }
                }
                Action::Start(data, period) if self.enabled_rx() => {
                    if self.regs[1] & bit::CR2_ABREN != 0
                        && self.regs[7] & bit::ISR_ABRF == 0
                        && !self.learn_rate(data, period)
                    {
                        self.regs[7] |= bit::ISR_ABRE | bit::ISR_ABRF;
                        self.deliver(data, bit::ISR_FE as u8);
                        continue;
                    }
                    let (data, errors) = crate::ip::serial::sample(
                        data,
                        self.rx_word_mask().count_ones(),
                        period,
                        self.bit_ticks(1, 1),
                        self.regs[0] & bit::CR1_OVER8 != 0,
                        self.regs[2] & bit::CR3_ONEBIT != 0,
                    );
                    self.push_rx_with_errors(data, errors, t);
                }
                _ => {}
            }
        }
    }
    // RM0444 §33.5.9. Rephase at the end of the measured prefix.
    fn baud_edge(&mut self, at: Tick, high: bool, width: u8) -> bool {
        let mode = self.regs[1] >> 21 & 3;
        let w = self.timing();
        let Some(start) = w.baud_start else {
            if !high {
                w.baud_start = Some(at);
                w.baud_edges = 0;
                w.baud_bad = false;
            }
            return true;
        };
        if high != w.baud_edges.is_multiple_of(2) {
            return true;
        }
        w.baud_edges = w.baud_edges.saturating_add(1);
        let edge = w.baud_edges;
        if mode == 3 && (3..=8).contains(&edge) {
            // BR0 is the reference until BR6. A transition crossing either
            // adjacent vote window cannot be synchronized with that bit.
            let rate = if self.regs[0] & bit::CR1_OVER8 != 0 {
                8
            } else {
                16
            };
            let center = u64::from(edge - 2) * rate;
            let margin = rate / 2 - u64::from(self.regs[2] & bit::CR3_ONEBIT == 0);
            let since_bit0 =
                at.0.saturating_sub(start.0.saturating_add(self.bit_ticks(2, 1)));
            if since_bit0 < self.bit_ticks(center - margin, rate)
                || since_bit0 > self.bit_ticks(center + margin, rate)
            {
                self.timing().baud_bad = true;
            }
        }
        let elapsed = match (mode, edge) {
            (1, 1) => return true,
            (_, 1) => 1,
            (1 | 3, 2) => 2,
            (2, 2) | (3, 8) => 8,
            _ => return false,
        };
        let period = at.0.saturating_sub(start.0) / u64::from(elapsed);
        if !self.set_rate(period) {
            self.regs[7] |= bit::ISR_ABRF | bit::ISR_ABRE;
            self.deliver(0, bit::ISR_FE as u8);
            self.timing().cancel_baud();
            return true;
        }
        let over = self.regs[0] & bit::CR1_OVER8 != 0;
        let one = self.regs[2] & bit::CR3_ONEBIT != 0;
        self.timing()
            .resume_samples(at, period, width, over, one, elapsed);
        true
    }
    fn learn_rate(&mut self, data: u16, period: u64) -> bool {
        let valid = match self.regs[1] >> 21 & 3 {
            0 => data & 1 != 0,
            1 => data & 3 == 1,
            2 => data == 0x7f,
            _ => data == 0x55,
        };
        if !valid || !self.set_rate(period) {
            return false;
        }
        self.regs[7] = (self.regs[7] & !bit::ISR_ABRE) | bit::ISR_ABRF;
        true
    }
    fn set_rate(&mut self, period: u64) -> bool {
        let over = self.regs[0] & bit::CR1_OVER8 != 0;
        if period == 0 {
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
        true
    }
}

impl<I: UsartV2Instance> UsartV2<I> {
    /// CPHA=0 presents the next bit before the capture edge. Looking at
    /// the pad must not consume TDR or raise an underrun.
    pub fn slave_pad(&self, nss: bool) -> Option<bool> {
        let b = self.regs[1];
        if !self.tx_enabled() || b & bit::CR2_SLVEN == 0 || nss && b & bit::CR2_DIS_NSS == 0 {
            return None;
        }
        let (edges, last) = self
            .timing
            .as_ref()
            .map_or((0, 0), |w| (w.slave_edges, w.slave_tx));
        let phase = b & bit::CR2_CPHA != 0;
        let slot = if phase && edges == 0 {
            self.rx_word_mask().count_ones() - 1
        } else {
            u32::from(edges.saturating_sub(u8::from(phase))) / 2
        };
        let word = if edges == 0 && !phase && self.regs[7] & bit::ISR_UDR == 0 {
            self.tx_fifo
                .front()
                .map_or(last, |&word| self.encode_word(word))
        } else {
            last
        };
        Some(word & (1 << slot) != 0)
    }

    /// Apply an external CK transition with the levels of NSS and RX at that edge.
    pub fn slave_edge(&mut self, at: Tick, nss: bool, ck: bool, rx: bool) -> Option<bool> {
        if at < self.now {
            return None;
        }
        self.sync(at);
        let b = self.regs[1];
        if !self.clock_enabled || self.regs[0] & 1 == 0 || b & bit::CR2_SLVEN == 0 {
            return None;
        }
        if nss && b & bit::CR2_DIS_NSS == 0 {
            self.timing().slave_edges = 0;
            return None;
        }
        let leading = ck != (b & bit::CR2_CPOL != 0);
        let sample = leading == (b & bit::CR2_CPHA == 0);
        let edge = self.timing().slave_edges;
        if leading != edge.is_multiple_of(2) {
            return None;
        }
        let tx = self.enabled_tx();
        if edge == 0 {
            self.timing().slave_rx = 0;
            if tx {
                if self.regs[7] & bit::ISR_UDR == 0 {
                    if let Some(word) = self.tx_fifo.pop_front() {
                        let word = self.encode_word(word);
                        self.timing().slave_tx = word;
                    } else {
                        self.regs[7] |= bit::ISR_UDR;
                    }
                }
                self.regs[7] &= !bit::ISR_TC;
                self.refresh();
            }
        }
        let mask = 1 << (edge / 2);
        let w = self.timing();
        let out = w.slave_tx & mask != 0;
        if sample && rx {
            w.slave_rx |= mask;
        }
        w.emit(WireEvent::Ck(at, ck, sample));
        w.slave_edges += 1;
        if u32::from(edge) + 1 == 2 * self.rx_word_mask().count_ones() {
            let w = self.timing();
            w.slave_edges = 0;
            let (input, output) = (w.slave_rx, w.slave_tx);
            if self.enabled_rx() {
                self.deliver(input, 0);
            }
            if tx {
                self.tx.push(TxFrame {
                    data: output,
                    end: at,
                });
                if self.tx_fifo.is_empty() {
                    self.regs[7] |= bit::ISR_TC;
                }
            }
        }
        tx.then_some(out)
    }
}
