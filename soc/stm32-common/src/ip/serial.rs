//! Serial wire types shared by the USART register models, so hosts and board
//! transcripts see one frame type across register generations.
use mimop::time::Tick;

/// Completed transmit frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TxFrame {
    /// Data bits as written; parity is not synthesized.
    pub data: u16,
    /// Exact final tick of the frame.
    pub end: Tick,
}

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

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
pub(crate) enum Action {
    CardClock(u64),
    BreakStop,
    PadBreak,
    PadStart,
    IrPulse(u64, u8),
    IrIdle,
    Sample(u8, bool),
    Start(u16, u64),
    Break(u64),
    Detect,
    Nack,
    CardSample(bool),
    CardCheck,
    CardEnd,
    CardReady,
    CardDrive(bool),
    Guard,
    Edge(bool, bool, u32, bool),
    Tx(bool),
    Ready,
    Disable,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Timing {
    pub break_active: bool,
    pub readback: bool,
    pub peer_low: bool,
    pub pad_busy: bool,
    pub baud_start: Option<Tick>,
    pub baud_edges: u8,
    pub baud_bad: bool,
    low: bool,
    ir_low: bool,
    votes: u8,
    sampled: u16,
    errors: u8,
    width: u8,
    one: bool,
    pub slave_edges: u8,
    pub slave_tx: u16,
    pub slave_rx: u16,
    pub guard: bool,
    pub retry: Option<u16>,
    pub retries: u8,
    pub nack: bool,
    pub pulling_low: bool,
    pub rx_retries: u8,
    pub card_low: bool,
    card_votes: u8,
    pub card_failed: bool,
    pub block: u16,
    pub card_ready: bool,
    pub rejected: bool,
    pub tx: Option<bool>,
    pub ck: Option<bool>,
    pub clock_rx: Option<bool>,
    pub reply: Option<u16>,
    pub received: Option<u16>,
    #[serde(skip)]
    pub peer: Option<fn(Tick, bool) -> bool>,
    pub driver: bool,
    pub waiting: bool,
    pub pending: VecDeque<(Tick, Action)>,
    pub timeout: Option<Tick>,
    pub timeout_start: Tick,
    #[serde(skip)]
    pub trace: Option<Vec<WireEvent>>,
}
impl Timing {
    pub fn valid(&self, now: Tick) -> bool {
        self.timeout.is_none_or(|t| t >= now)
            && self.pending.iter().map(|e| e.0).is_sorted()
            && self.pending.front().is_none_or(|e| e.0 >= now)
            && self.retries <= 7
            && self.rx_retries <= 7
            && self.width <= 9
            && self.votes <= 2
            && self.slave_edges < 18
            && !self
                .pending
                .iter()
                .any(|(_, a)| matches!(a, Action::CardClock(0)))
    }
    pub fn schedule(&mut self, t: Tick, event: Action) {
        let i = self.pending.partition_point(|(at, _)| *at <= t);
        self.pending.insert(i, (t, event));
    }
    pub fn delay(&mut self, dt: u64) {
        self.timeout_start.0 = self.timeout_start.0.saturating_add(dt);
        for t in self
            .timeout
            .iter_mut()
            .chain(self.baud_start.iter_mut())
            .chain(self.pending.iter_mut().map(|v| &mut v.0))
        {
            t.0 = t.0.saturating_add(dt);
        }
    }
}

impl Timing {
    pub fn card_clock(&mut self, now: Tick, half: u64) {
        // Rebinding a restored observer or rewriting unrelated fields preserves CK phase.
        if half != 0
            && self
                .pending
                .iter()
                .any(|(_, a)| matches!(a,Action::CardClock(old) if *old==half))
        {
            return;
        }

        self.pending
            .retain(|(_, a)| !matches!(a, Action::CardClock(_)));
        if half != 0
            && let Some(next) = now.0.checked_add(half)
        {
            self.schedule(Tick(next), Action::CardClock(half));
        }
    }
    pub fn toggle_card(&mut self, t: Tick, half: u64) {
        let level = !self.ck.unwrap_or(false);
        self.ck = Some(level);
        self.emit(WireEvent::Ck(t, level, false));
        if let Some(next) = t.0.checked_add(half) {
            self.schedule(Tick(next), Action::CardClock(half));
        }
    }
    pub fn emit(&mut self, e: WireEvent) {
        if let Some(trace) = &mut self.trace {
            trace.push(e);
        }
    }
    pub fn edges(
        &mut self,
        at: Tick,
        word: u16,
        width: u32,
        cr2: u32,
        clock: bool,
        pulse: Option<u64>,
        ticks: impl Fn(u64, u64) -> u64,
    ) {
        use super::usart_v2::bit::*;
        let time = |n, d| Tick(at.0.saturating_add(ticks(n, d)));
        if clock {
            self.received = self.reply.take().or_else(|| self.peer.map(|_| 0));
            let count = width - u32::from(cr2 & CR2_LBCL == 0);
            for i in 0..count * 2 {
                let trailing = i & 1 != 0;
                self.schedule(
                    time(u64::from(3 + i), 2),
                    Action::Edge(
                        (cr2 & CR2_CPOL != 0) ^ !trailing,
                        (cr2 & CR2_CPHA != 0) == trailing,
                        i / 2,
                        word & (1 << (i / 2)) != 0,
                    ),
                );
            }
        }
        if self.trace.is_none() && !self.readback {
            return;
        }
        if let Some(length) = pulse {
            for i in 0..=width {
                if ((word << 1) >> i) & 1 == 0 {
                    let start = time(i.into(), 1);
                    self.schedule(start, Action::Tx(true));
                    self.schedule(Tick(start.0.saturating_add(length)), Action::Tx(false));
                }
            }
            return;
        }
        let start = cr2 & CR2_TXINV != 0;
        self.tx = Some(start);
        self.emit(WireEvent::Tx(at, start));
        let mut previous = start;
        for slot in 0..=width {
            let level = if slot == width {
                !start
            } else {
                word & (1 << slot) != 0
            };
            if level != previous {
                self.schedule(time(u64::from(slot + 1), 1), Action::Tx(level));
                previous = level;
            }
        }
    }
    pub fn clock_edge(&mut self, t: Tick, level: bool, sample: bool, i: u32, tx: bool) {
        self.ck = Some(level);
        if sample && i < 9 {
            if let Some(high) = self.clock_rx {
                *self.received.get_or_insert(0) |= u16::from(high) << i;
            } else if self.peer.is_some_and(|peer| peer(t, tx)) {
                *self.received.get_or_insert(0) |= 1 << i;
            }
        }
        self.emit(WireEvent::Ck(t, level, sample));
    }
}

/// Sample a start/data/stop waveform at the receiver's oversampling clock.
pub(crate) fn sample(
    word: u16,
    width: u32,
    sender: u64,
    receiver: u64,
    over8: bool,
    one: bool,
) -> (u16, u8) {
    if sender == 0 || receiver == 0 || sender == receiver {
        return (word, 0);
    }
    let rate = if over8 { 8 } else { 16 };
    let mut data = 0;
    let mut errors = 0;
    for slot in 1..=width + 1 {
        let center = slot * rate + rate / 2;
        let high = |point: u32| {
            let n =
                u128::from(point) * u128::from(receiver) / (u128::from(sender) * u128::from(rate));
            n > u128::from(width) || (n != 0 && word & (1 << (n - 1)) != 0)
        };
        let bit = if one {
            high(center)
        } else {
            let votes = (center - 1..=center + 1).filter(|&p| high(p)).count();
            if votes == 1 || votes == 2 {
                errors |= 4;
            }
            votes >= 2
        };
        if slot <= width {
            data |= u16::from(bit) << (slot - 1);
        } else if !bit {
            errors |= 2;
        }
    }
    (data, errors)
}

/// Resolve an open-drain transmitter at the remote frame's data sample points.
pub(crate) fn overlap(local: u16, tx_end: Tick, rx_end: Tick, period: u64, width: u32) -> u16 {
    if period == 0 {
        return local;
    }
    let offset = i128::from(rx_end.0) - i128::from(tx_end.0);
    let mut mask = 0;
    for i in 0..width {
        let slot =
            i128::from(i + 1) + (offset + i128::from(period / 2)).div_euclid(i128::from(period));
        if slot < 0 || slot > i128::from(width) || slot > 0 && local & (1 << (slot - 1)) != 0 {
            mask |= 1 << i;
        }
    }
    mask
}

impl Timing {
    // RM0444 §33.5.18. Only accept pulses that have survived two PSC cycles.
    pub fn ir_edge(&mut self, at: Tick, high: bool, psc: u64, period: u64, width: u8) {
        if self.ir_low != high {
            return;
        }
        self.ir_low = !high;
        if high {
            self.pending.retain(|e| !matches!(e.1, Action::IrPulse(..)));
        } else if psc > 0 && period > 0 {
            self.schedule(
                Tick(at.0.saturating_add(2 * psc)),
                Action::IrPulse(period, width),
            );
        }
    }

    pub fn ir_pulse(&mut self, at: Tick, period: u64, width: u8) {
        self.pending.retain(|e| !matches!(e.1, Action::IrIdle));
        self.rx_edge(at, false, width, false, false, 0, 0, |n, d| {
            period.saturating_mul(n) / d
        });
        self.schedule(Tick(at.0.saturating_add(period)), Action::IrIdle);
    }
    pub fn ir_idle(&mut self) {
        self.low = false;
    }

    // RM0444 figure 318. Schedule from the falling edge to avoid accumulating
    // rounding error across slots. Only an externally driven RX uses this queue.
    pub fn rx_edge(
        &mut self,
        at: Tick,
        high: bool,
        width: u8,
        over8: bool,
        one: bool,
        lin: u64,
        stop: u8,
        ticks: impl Fn(u64, u64) -> u64,
    ) {
        if self.low != high {
            return;
        }
        self.low = !high;
        if high {
            self.pending.retain(|e| !matches!(e.1, Action::PadBreak));
            return;
        }
        let period = ticks(1, 1);
        if period == 0 {
            return;
        }
        if lin != 0 {
            self.schedule(Tick(at.0.saturating_add(ticks(lin, 1))), Action::PadBreak);
        }
        if self.width != 0 {
            return;
        }
        self.width = width;
        self.one = one;
        self.votes = 0;
        self.errors = 0;
        self.sampled = 0;
        self.schedule(Tick(at.0.saturating_add(period)), Action::PadStart);
        self.sample_slots(at, over8, 0, stop, ticks);
    }

    pub fn cancel_baud(&mut self) {
        if self.baud_start.take().is_some() {
            self.pending.retain(|e| {
                !matches!(
                    e.1,
                    Action::Sample(..) | Action::PadStart | Action::CardCheck | Action::CardEnd
                )
            });
            self.width = 0;
            self.votes = 0;
            self.pad_busy = false;
            self.low = false;
        }
    }

    pub fn resume_samples(
        &mut self,
        at: Tick,
        period: u64,
        width: u8,
        over8: bool,
        one: bool,
        elapsed: u8,
    ) {
        self.pending.retain(|e| {
            !matches!(
                e.1,
                Action::Sample(..) | Action::PadStart | Action::CardCheck | Action::CardEnd
            )
        });
        if elapsed <= 2 {
            self.errors = 0;
            self.sampled = u16::from(elapsed == 2);
        }
        self.width = width;
        self.one = one;
        self.low = elapsed != 1;
        self.votes = 0;
        self.sample_slots(at, over8, elapsed, 0, |n, d| period.saturating_mul(n) / d);
    }

    fn sample_slots(
        &mut self,
        at: Tick,
        over8: bool,
        elapsed: u8,
        stop: u8,
        ticks: impl Fn(u64, u64) -> u64,
    ) {
        let (one, width) = (self.one, self.width);
        let rate = if over8 { 8 } else { 16 };
        let mut point = |slot, offset: u64, last| {
            let delta = ticks(offset, rate);
            self.schedule(Tick(at.0.saturating_add(delta)), Action::Sample(slot, last));
        };
        if elapsed == 0 {
            for pos in [2, 4, 6] {
                point(0, pos * rate / 16, pos == 6);
            }
        }
        for slot in elapsed + 1..=width + 2 {
            let extra = if slot == width + 2 {
                match stop {
                    1 => break,
                    2 => rate,
                    3 => rate / 2,
                    _ => 0,
                }
            } else {
                0
            };
            let center = u64::from(slot - 1 - elapsed) * rate + extra + rate / 2;
            if one && slot > 1 {
                point(slot, center, true);
            } else {
                for pos in center - 1..=center + 1 {
                    point(slot, pos, pos == center + 1);
                }
            }
        }
        if matches!(stop, 1 | 3) {
            let start = 2 * (u64::from(width) + 1);
            self.schedule(
                Tick(at.0.saturating_add(ticks(start + 1, 2))),
                Action::CardCheck,
            );
            self.schedule(
                Tick(at.0.saturating_add(ticks(start + u64::from(stop), 2))),
                Action::CardEnd,
            );
        }
    }

    // Decoded injection owns the receiver until its frame completes.
    pub fn bypass_pad(&mut self) {
        if self.readback {
            self.readback = false;
            self.pending.retain(|e| {
                !matches!(
                    e.1,
                    Action::Sample(..) | Action::PadStart | Action::CardCheck | Action::CardEnd
                )
            });
            self.width = 0;
            self.pad_busy = false;
            self.votes = 0;
            self.low = self.peer_low;
        }
    }

    pub fn sample_nack(&mut self, end: Tick, period: u64) {
        self.card_votes = 0;
        for n in [9, 8, 7] {
            self.schedule(
                Tick(end.0.saturating_sub(n * period / 16)),
                Action::CardSample(n == 7),
            );
        }
    }
    pub fn vote_nack(&mut self, last: bool) -> bool {
        self.card_votes += u8::from(self.card_low);
        last && self.card_votes >= 2
    }
    pub fn defer_card(&mut self, at: Tick, half: u64) -> bool {
        if std::mem::take(&mut self.card_ready) {
            return false;
        }
        self.guard = true;
        self.schedule(Tick(at.0.saturating_add(half)), Action::CardReady);
        true
    }
    pub fn card_word(&self) -> (u16, u8) {
        (self.sampled, self.errors)
    }
    pub fn vote(&mut self, action: Action) -> Option<(u16, u8)> {
        let Action::Sample(slot, last) = action else {
            self.width = 0;
            return (!std::mem::take(&mut self.rejected)).then_some(self.card_word());
        };
        let one = self.one;
        self.votes += u8::from(!self.low);
        if !last {
            return None;
        }
        let votes = std::mem::take(&mut self.votes);
        let single = one && slot > 1;
        let high = if single { votes != 0 } else { votes >= 2 };
        if !one && matches!(votes, 1 | 2) {
            self.errors |= 4;
        }
        if slot <= 1 {
            if high {
                self.pending.retain(|e| {
                    !matches!(
                        e.1,
                        Action::Sample(..) | Action::PadStart | Action::CardCheck | Action::CardEnd
                    )
                });
                self.width = 0;
            }
        } else if slot == self.width + 2 {
            if !high {
                self.errors |= 2;
            }
            if self.pending.iter().any(|e| matches!(e.1, Action::CardEnd)) {
                return None;
            }
            self.width = 0;
            return Some(self.card_word());
        } else if high {
            self.sampled |= 1 << (slot - 2);
        }
        None
    }
}
