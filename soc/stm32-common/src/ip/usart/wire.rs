use super::{bit::*, *};

impl Usart {
    pub(super) fn wire(&mut self) -> &mut Timing {
        self.timing.get_or_insert_with(Default::default)
    }
    pub(super) fn wire_due(&self) -> Option<Tick> {
        Some(self.timing.as_ref()?.pending.front()?.0)
    }
    pub(super) fn update_card_clock(&mut self) {
        let half = if self.clock_enabled
            && self.cr1 & bit::CR1_UE != 0
            && self.cr3 & CR3_SCEN != 0
            && self.cr2 & CR2_CLKEN != 0
        {
            u64::from(self.gtpr & 31) * u64::from(self.apb)
        } else {
            0
        };
        if half == 0 && self.timing.is_none() {
            return;
        }
        let now = self.now;
        self.wire().card_clock(now, half);
    }
    pub fn observe_wire(&mut self) {
        self.wire().trace.get_or_insert_default();
        self.update_card_clock();
    }
    pub fn take_wire_events(&mut self) -> Vec<WireEvent> {
        self.timing
            .as_mut()
            .and_then(|w| w.trace.as_mut())
            .map(std::mem::take)
            .unwrap_or_default()
    }
    pub fn single_wire(&self) -> bool {
        self.cr3 & (CR3_HDSEL | CR3_SCEN) != 0
    }
    pub fn sample_cts(&mut self, high: bool, now: Tick) -> bool {
        if high == self.cts_high {
            return false;
        }
        self.sync(now);
        self.cts_high = high;
        if self.cr3 & CR3_CTSE == 0 {
            return false;
        }
        self.sr |= SR_CTS;
        self.start(now);
        true
    }
    pub fn rts_high(&self) -> Option<bool> {
        (self.cr3 & CR3_RTSE != 0 && self.enabled_rx()).then_some(self.sr & SR_RXNE != 0)
    }
    pub fn push_break(&mut self, at: Tick, low: u64) {
        let t = at.max(self.now);
        self.wire().schedule(t, Action::Break(low));
    }
    /// Supply a transition on the selected physical receive pad.
    pub fn rx_pad(&mut self, high: bool, at: Tick) {
        self.sync(at);
        let high = if self.cr3 & bit::CR3_HDSEL != 0 {
            let w = self.wire();
            w.peer_low = !high;
            high && w.tx != Some(false)
        } else {
            high
        };
        self.sample_pad(high, at);
    }
    fn readback_edge(&mut self, at: Tick) {
        let w = self.wire();
        if w.readback {
            let high = !w.peer_low && w.tx != Some(false);
            self.sample_pad(high, at);
        }
    }
    fn sample_pad(&mut self, high: bool, at: Tick) {
        if self.cr3 & bit::CR3_SCEN != 0 {
            if self.wire().pulling_low {
                return;
            }
            if let Some(shift) = self.shift
                && shift.data.is_some()
            {
                self.wire().card_low = !high;
                let sample = Tick(shift.end.0.saturating_sub(self.period() / 2));
                if !high
                    && sample >= at
                    && !self
                        .wire()
                        .pending
                        .iter()
                        .any(|e| matches!(e.1, Action::CardSample))
                {
                    self.wire().schedule(sample, Action::CardSample);
                }
                return;
            }
        }
        if !self.enabled_rx() {
            return;
        }
        let (a, b, c) = (self.cr1, self.cr2, self.cr3);
        if b & bit::CR2_CLKEN != 0 && c & bit::CR3_SCEN == 0 {
            self.wire().clock_rx = Some(high);
            return;
        }
        let period = self.period();
        let width = self.data_mask().count_ones() as u8;
        if c & bit::CR3_IREN != 0 {
            if self.shift.is_none() {
                let psc = u64::from(self.apb) * u64::from(self.gtpr & 255);
                self.wire().ir_edge(at, high, psc, period, width);
            }
            return;
        }
        let lin = if b & bit::CR2_LINEN != 0 {
            10 + u64::from(b >> 5 & 1)
        } else {
            0
        };

        let stop = if c & bit::CR3_SCEN != 0 {
            (self.cr2 >> 12 & 3) as u8
        } else {
            0
        };
        self.wire().rx_edge(
            at,
            high,
            width,
            a & bit::CR1_OVER8 != 0,
            c & bit::CR3_ONEBIT != 0,
            lin,
            stop,
            |n, d| period.saturating_mul(n) / d,
        );
    }
    pub fn push_timed_rx(&mut self, data: u16, period: u64, at: Tick) {
        let t = at.max(self.now);
        self.wire().schedule(t, Action::Start(data, period));
    }
    pub fn clock_reply(&mut self, data: u16) {
        self.wire().reply = Some(data);
    }
    pub fn clock_peer(&mut self, peer: fn(Tick, bool) -> bool) {
        self.wire().peer = Some(peer);
    }
    pub fn nack_at(&mut self, at: Tick) {
        let t = at.max(self.now);
        self.wire().schedule(t, Action::Nack);
    }
    pub(super) fn deliver(&mut self, data: u16, errors: u8) {
        if self.cr1 & CR1_WAKE != 0 {
            let mark = (self.data_mask() + 1) >> (1 + u32::from(self.cr1 & CR1_PCE != 0));
            if data & mark != 0 {
                if (u32::from(data) ^ self.cr2) & 15 == 0 {
                    self.cr1 &= !CR1_RWU;
                } else {
                    self.cr1 |= CR1_RWU;
                }
            }
        }
        if self.cr1 & CR1_RWU != 0 {
            return;
        }
        self.sr |= u32::from(errors);
        if self.sr & SR_RXNE != 0 {
            self.sr |= SR_ORE;
        } else {
            self.dr = data;
            self.sr |= SR_RXNE;
        }
    }
    fn encode_word(&self, data: u16) -> u16 {
        let mask = self.data_mask();
        let mut word = data & mask;
        if self.cr1 & CR1_PCE != 0 {
            word &= mask >> 1;
            word |= (((word.count_ones() ^ (self.cr1 >> 9)) & 1) as u16) * ((mask + 1) >> 1);
        }
        word
    }
    pub fn tx_pad_at(&self, at: Tick) -> Option<bool> {
        if self.timing.as_ref().is_some_and(|w| w.pulling_low) {
            return Some(false);
        }
        if !self.tx_enabled() {
            return None;
        }
        if self.timing.as_ref().is_some_and(|w| w.break_active) {
            return Some(self.cr1 & CR1_SBK == 0);
        }
        let ir = self.cr3 & CR3_IREN != 0;
        let Some(Shift {
            data: Some(data),
            end,
        }) = self.shift
        else {
            return Some(!ir);
        };
        let elapsed = self.duration()?.saturating_sub(end.0.saturating_sub(at.0));
        let period = self.period();
        let slot = elapsed / period;
        let level = slot > u64::from(self.data_mask().count_ones())
            || (self.encode_word(data) << 1) & (1 << slot) != 0;
        if ir {
            let pulse = if self.cr3 & CR3_IRLP != 0 {
                3 * u64::from(self.apb) * u64::from(self.gtpr & 255)
            } else {
                period * 3 / 16
            };
            return Some(!level && elapsed % period < pulse);
        }
        Some(level)
    }
    pub(super) fn drive(&mut self, at: Tick, data: u16) {
        let mask = self.data_mask();
        let word = self.encode_word(data);
        if self.single_wire()
            && let Some(r) = &self.rx_shift
        {
            let local = crate::ip::serial::overlap(
                word,
                Tick(at.0 + self.duration().unwrap_or_default()),
                r.end,
                self.period(),
                mask.count_ones(),
            );
            let r = self.rx_shift.as_mut().unwrap();
            r.data &= local;
            r.errors |= SR_NF as u8;
            self.wire().emit(WireEvent::Collision(at));
        }
        let period = self.period();
        let pulse = (self.cr3 & CR3_IREN != 0).then(|| {
            if self.cr3 & CR3_IRLP != 0 {
                3 * u64::from(self.apb) * u64::from(self.gtpr & 255)
            } else {
                period * 3 / 16
            }
        });
        let cr2 = self.cr2;
        let clock = cr2 & CR2_CLKEN != 0 && self.cr3 & CR3_SCEN == 0;
        let readback =
            self.cr3 & bit::CR3_HDSEL != 0 && self.enabled_rx() && self.rx_shift.is_none();
        let w = self.wire();
        w.readback = readback;
        w.emit(WireEvent::Drive(at, word));
        w.edges(at, word, mask.count_ones(), cr2, clock, pulse, |n, d| {
            period * n / d
        });
        self.readback_edge(at);
    }
    pub(super) fn release(&mut self, t: Tick) {
        let w = self.wire();
        w.tx = None;
        w.emit(WireEvent::Release(t));
        let received = w.received.take();
        w.readback = false;
        if self.enabled_rx()
            && let Some(word) = received
        {
            self.deliver(word, 0);
        }
        if self.cr3 & CR3_SCEN != 0 && self.gtpr >> 8 != 0 {
            let end = Tick(t.0 + self.period() * u64::from(self.gtpr >> 8));
            self.wire().guard = true;
            self.wire().schedule(end, Action::Guard);
        }
    }
    pub(super) fn service_wire(&mut self, t: Tick) {
        while self.wire_due() == Some(t) {
            match self.wire().pending.pop_front().unwrap().1 {
                Action::Edge(level, sample, i, tx) => {
                    self.wire().clock_edge(t, level, sample, i, tx)
                }
                Action::BreakStop => {
                    self.cr1 &= !CR1_SBK;
                    self.wire().emit(WireEvent::Tx(t, true));
                }
                Action::CardClock(half) => self.wire().toggle_card(t, half),
                Action::Tx(level) => {
                    self.wire().tx = Some(level);
                    self.wire().emit(WireEvent::Tx(t, level));
                    self.readback_edge(t);
                }
                Action::Break(low) if self.enabled_rx() => {
                    let threshold = self.period() * (10 + u64::from(self.cr2 & CR2_LBDL != 0));
                    if self.cr2 & CR2_LINEN != 0 && threshold > 0 && low >= threshold {
                        self.wire().schedule(Tick(t.0 + threshold), Action::Detect);
                    }
                    if self.duration().is_some_and(|d| low >= d) {
                        self.push_rx_with_errors(0, SR_FE as u8, t);
                    }
                }
                Action::Detect if self.enabled_rx() && self.cr2 & CR2_LINEN != 0 => {
                    self.sr |= SR_LBD
                }
                Action::Guard => {
                    self.wire().guard = false;
                    if self.tdr.is_none() {
                        self.sr |= SR_TC;
                    }
                    self.start(t);
                }
                Action::CardSample
                    if self.wire().card_low && self.shift.is_some_and(|s| s.data.is_some()) =>
                {
                    self.wire().schedule(t, Action::Nack);
                }
                Action::CardDrive(low) => {
                    self.wire().pulling_low = low;
                    self.wire().emit(WireEvent::Tx(t, !low));
                }
                Action::Nack
                    if self.cr3 & CR3_SCEN != 0
                        && self.shift.is_some_and(|s| {
                            s.data.is_some() && s.end.0 - t.0 <= self.period() * 3 / 2
                        }) =>
                {
                    self.sr |= SR_FE
                }
                Action::IrPulse(period, width) => self.wire().ir_pulse(t, period, width),
                Action::IrIdle => self.wire().ir_idle(),
                Action::PadStart => self.idle_due = None,
                Action::PadBreak if self.enabled_rx() && self.cr2 & bit::CR2_LINEN != 0 => {
                    self.sr |= SR_LBD
                }
                Action::CardReady => {
                    self.wire().card_ready = true;
                    self.wire().guard = false;
                    self.start(t);
                }
                Action::CardCheck => {
                    let (data, _) = self.wire().card_word();
                    if self.cr3 & (CR3_SCEN | CR3_NACK) == CR3_SCEN | CR3_NACK
                        && self.cr1 & CR1_PCE != 0
                        && (data.count_ones() ^ (self.cr1 >> 9)) & 1 != 0
                    {
                        let period = self.period();
                        self.wire().schedule(t, Action::CardDrive(true));
                        self.wire()
                            .schedule(Tick(t.0.saturating_add(period)), Action::CardDrive(false));
                    }
                }
                a @ (Action::Sample(..) | Action::CardEnd) => {
                    if let Some((data, errors)) = self.wire().vote(a)
                        && self.enabled_rx()
                    {
                        let errors = errors
                            | u8::from(
                                self.cr1 & CR1_PCE != 0
                                    && (data.count_ones() ^ (self.cr1 >> 9)) & 1 != 0,
                            );
                        if self.cr3 & CR3_HDSEL != 0
                            && let Some(tx) = self.shift.and_then(|s| s.data)
                        {
                            let mask = self.data_mask() >> u32::from(self.cr1 & CR1_PCE != 0);
                            if (data ^ tx) & mask != 0 {
                                self.wire().emit(WireEvent::Collision(t));
                            }
                        }
                        self.deliver(data, errors);
                        self.idle_due = self.duration().map(|d| Tick(t.0.saturating_add(d)));
                    }
                }
                Action::Start(data, period) if self.enabled_rx() => {
                    let (data, errors) = super::super::serial::sample(
                        data,
                        self.data_mask().count_ones(),
                        period,
                        self.period(),
                        self.cr1 & CR1_OVER8 != 0,
                        self.cr3 & CR3_ONEBIT != 0,
                    );
                    self.push_rx_with_errors(data, errors, t);
                }
                _ => {}
            }
        }
    }
}
impl Usart {
    pub fn clock_level(&self) -> Option<bool> {
        if self.cr3 & bit::CR3_SCEN != 0 {
            let w = self.timing.as_ref()?;
            return w
                .pending
                .iter()
                .any(|e| matches!(e.1, Action::CardClock(_)))
                .then_some(w.ck.unwrap_or(false));
        }
        (self.tx_enabled() && self.cr2 & CR2_CLKEN != 0).then(|| {
            self.timing
                .as_ref()
                .and_then(|w| w.ck)
                .unwrap_or(self.cr2 & CR2_CPOL != 0)
        })
    }
    pub fn flow_enabled(&self) -> bool {
        self.cr3 & (CR3_RTSE | CR3_CTSE) != 0
    }
    pub fn unsupported(&self) -> Option<&'static str> {
        if self.cr1 & CR1_UE == 0 {
            return None;
        }
        if self.cr1 & CR1_OVER8 != 0 && self.brr & 8 != 0 {
            return Some("USART_CR1.OVER8 with BRR bit 3");
        }
        if self.cr3 & CR3_IREN != 0 && self.cr3 & CR3_IRLP != 0 && self.gtpr & 255 == 0 {
            return Some("USART_CR3.IRLP with zero GTPR.PSC");
        }
        None
    }
}
