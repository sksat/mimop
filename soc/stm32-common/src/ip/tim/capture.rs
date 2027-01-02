//! Input capture state and edge selection (RM0383 §§12–14).
use super::{Tim, TimInstance, reg, signal::PAD};
use mimop::time::Tick;

impl<I: TimInstance> Tim<I> {
    /// SoC integration: resolve the TI source for a channel index in 0..4.
    pub fn input_source(&self, channel: usize) -> Option<usize> {
        if self.input_mask & (1 << channel) == 0 || self.get(reg::CCER) & (1 << (channel * 4)) == 0
        {
            return None;
        }
        let mode =
            self.get(if channel < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((channel % 2) * 8) & 3;
        match mode {
            1 => Some(channel),
            2 => Some(channel ^ 1),
            _ => None,
        }
    }

    pub(super) fn sms(&self) -> u32 {
        let sm = self.get(reg::SMCR);
        sm & 7 | (sm >> 13 & 8)
    }
    pub(super) fn ts(&self) -> u32 {
        let sm = self.get(reg::SMCR);
        sm >> 4 & 7 | sm >> 17 & 24
    }
    fn trigger_pin(&self) -> Option<usize> {
        match self.ts() {
            4 | 5 => Some(0),
            6 => Some(1),
            _ => None,
        }
    }
    fn inverted(&self, ch: usize) -> bool {
        self.get(reg::CCER) & (2 << (4 * ch)) != 0
    }
    pub(super) fn internal_clock(&self) -> bool {
        if self.get(reg::SMCR) & 0x4000 != 0 {
            return false;
        }
        match self.sms() {
            5 if self.ts() < 4 => self.bridge.as_ref().is_some_and(|b| b.gate),
            5 if self.ts() == 7 => self.bridge.as_ref().is_some_and(|b| b.aux[0]),
            1..=3 | 7 => false,
            5 => self
                .trigger_pin()
                .is_some_and(|i| self.ti_levels[i] ^ self.inverted(i)),
            _ => true,
        }
    }
    /// Signals that reach TI1 to TI4 (0..4), ETR (4) or OCREF_CLR (5) in its current use.
    pub(super) fn listens(&self, input: usize) -> u32 {
        let (used, select) = match input {
            0..=3 => (
                self.uses_ti(input)
                    || input < 3 && self.get(reg::CR2) & 128 != 0 && self.uses_ti(0),
                self.input_route(input),
            ),
            4 => (self.uses_etr(), self.route_register(0x60) >> 14),
            _ => (!self.clears_from_etr() && self.clear_channels() != 0, 0),
        };
        if used {
            self.id.signals(input, self.get(reg::OR), select)
        } else {
            0
        }
    }
    /// Whether a pad feeds a capture, encoder or slave trigger.
    pub fn uses_input(&self, source: usize) -> bool {
        source < 4 && self.listens(source) & PAD != 0
    }
    /// The timer and channel whose pad this timer captures in place of its own.
    pub fn linked_input(&self, source: usize) -> Option<(usize, usize)> {
        let link = self
            .id
            .linked_input(source, self.get(reg::OR), self.input_route(source))?;
        self.uses_ti(source).then_some(link)
    }
    fn uses_etr(&self) -> bool {
        self.clears_from_etr() && self.clear_channels() != 0
            || self.get(reg::SMCR) & 0x4000 != 0
            || self.sms() >= 4 && self.ts() == 7
    }
    fn uses_ti(&self, source: usize) -> bool {
        match self.sms() {
            1..=3 if source < 2 => true,
            4..=8 if self.trigger_pin() == Some(source) => true,
            _ if source == 0 && self.ts() == 4 && self.uses_trigger() => true,
            _ => (0..self.id.capabilities().channels as usize)
                .any(|ch| self.input_source(ch) == Some(source)),
        }
    }
    fn external_tick(&mut self) {
        if self.get(reg::CR1) & 1 == 0 || self.active_arr == 0 {
            return;
        }
        if self.psc_phase == u64::from(self.active_psc) {
            self.psc_phase = 0;
            self.advance_steps(1);
        } else {
            self.psc_phase += 1;
        }
    }
    fn slave_edge(&mut self, source: usize, level: bool) -> bool {
        let sms = self.sms();
        if (1..=3).contains(&sms) && source < 2 {
            let other = self.ti_levels[source ^ 1] ^ self.inverted(source ^ 1);
            let down = (level ^ self.inverted(source)) == other;
            let down = down ^ (source == 1);
            self.set(
                reg::CR1,
                (self.get(reg::CR1) & !16) | (u32::from(down) << 4),
            );
            if sms == 3
                || (source ^ usize::from(self.id.reversed_encoder_modes())) + 1 == sms as usize
            {
                self.external_tick();
            }
            return false;
        }
        if sms < 4 || self.trigger_pin() != Some(source) {
            return false;
        }
        let active = self.ts() == 4
            || self.get(reg::CCER) >> (4 * source) & 10 == 10
            || level ^ self.inverted(source);
        self.trigger(active)
    }
    fn trc(&self, ch: usize) -> bool {
        self.get(reg::CCER) & (1 << (ch * 4)) != 0
            && self.get(if ch < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((ch % 2) * 8) & 3 == 3
    }
    pub(super) fn uses_sof(&self) -> bool {
        self.id.usb_sof(self.ts(), self.get(reg::OR)) && self.uses_trigger()
    }
    pub(super) fn uses_can_cycle(&self) -> bool {
        self.id.can_cycle(self.ts()) && self.uses_trigger()
    }
    fn uses_trigger(&self) -> bool {
        self.sms() >= 4 || (0..4).any(|ch| self.trc(ch))
    }
    /// The TISEL field of a channel.
    pub fn input_route(&self, channel: usize) -> u32 {
        self.route_register(0x68) >> (8 * channel) & 15
    }
    pub(super) fn external_itr(&self) -> bool {
        self.id.dormant_trigger(self.ts())
            || self.id.usb_sof(self.ts(), self.get(reg::OR))
            || self.id.can_cycle(self.ts())
            || self.id.unconnected_itr(self.ts(), self.get(reg::OR))
    }
    pub(super) fn itr(&self) -> Option<(usize, bool)> {
        let ts = self.ts() as usize;
        if ts < 4 && !self.external_itr() && self.uses_trigger() {
            self.id.itr(ts)
        } else {
            None
        }
    }
    pub(super) fn trigger(&mut self, active: bool) -> bool {
        let forced = if active { self.fast_channels() } else { 0 };
        if forced == 0 {
            return self.slave_action(active);
        }
        let before = std::array::from_fn(|i| self.reference(i));
        let reset = self.slave_action(active);
        self.bridge.get_or_insert_with(Default::default).forced = forced;
        if self.get(reg::BDTR) & 255 != 0 {
            self.bridge_edges(before, false);
        }
        reset
    }
    fn slave_action(&mut self, active: bool) -> bool {
        let sms = self.sms();
        if !active && sms != 5 {
            return false;
        }
        if active && self.get(reg::CR2) & 5 == 5 {
            self.transfer_controls();
            self.set(reg::SR, self.get(reg::SR) | 32);
        }
        self.set(reg::SR, self.get(reg::SR) | 64);
        if matches!(sms, 6 | 8) {
            self.set(reg::CR1, self.get(reg::CR1) | 1);
        }
        if sms == 7 {
            self.external_tick();
        }
        if active
            && (0..if self.six_channels() { 6 } else { 4 })
                .any(|i| matches!(self.channel_mode(i), 8 | 9))
        {
            self.bridge.get_or_insert_with(Default::default).triggered = true;
        }
        if matches!(sms, 4 | 8) {
            self.psc_phase = 0;
            self.hclk_phase = 0;
            self.update(true);
            if let Some(b) = self.bridge.as_mut() {
                b.triggered = true;
            }
            let cr = self.get(reg::CR1);
            if cr & 0x60 != 0 {
                self.set(reg::CR1, cr & !16);
            }
            self.set(reg::CNT, if cr & 0x70 == 16 { self.active_arr } else { 0 });
            return true;
        }
        false
    }

    /// SoC integration: seed a TI source in 0..4 before sampling routed edges.
    pub fn prime_input(&mut self, source: usize, level: bool) {
        if source < 3 && self.get(reg::CR2) & 128 != 0 {
            self.ti_levels[0] = self.xor_input(source, level);
            self.cancel_filter(0);
            if source == 0 {
                return;
            }
        }
        self.ti_levels[source] = level;
        self.cancel_filter(source);
    }

    fn xor_input(&mut self, source: usize, level: bool) -> bool {
        let pads = &mut self.bridge.get_or_insert_with(Default::default).xor_pads;
        pads[source] = level;
        pads[0] ^ pads[1] ^ pads[2]
    }

    /// SoC integration: sample a routed TI source in 0..4 at the current SoC tick; returns whether capture state changed.
    pub fn sample_input(&mut self, source: usize, level: bool, now: Tick) -> bool {
        let (events, reset) = self.sample_edges(source, level, now);
        events != 0 || reset
    }

    /// Return individual CC pulses even when an earlier CCxIF is still set.
    pub fn capture_events(&mut self, source: usize, level: bool, now: Tick) -> u8 {
        self.sample_edges(source, level, now).0
    }

    /// Returns the channels that captured and whether TI1FP1 reset mode fired.
    pub(super) fn sample_edges(&mut self, source: usize, level: bool, now: Tick) -> (u8, bool) {
        if source < 3 && self.get(reg::CR2) & 128 != 0 {
            let combined = self.xor_input(source, level);
            let (captured, reset) = self.sample_ti(0, combined, now);
            if source == 0 {
                return (captured, reset);
            }
            let other = self.sample_ti(source, level, now);
            return (captured | other.0, reset || other.1);
        }
        self.sample_ti(source, level, now)
    }

    fn sample_ti(&mut self, source: usize, level: bool, now: Tick) -> (u8, bool) {
        if (self.filter_due.is_none() && self.ti_levels[source] == level) || !self.uses_ti(source) {
            return (0, false);
        }
        self.sync(now);
        if self.ti_levels[source] == level {
            self.cancel_filter(source);
            return (0, false);
        }
        let config =
            self.get(if source < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((source % 2) * 8);
        if self.enabled && config & 3 != 0 && config & 0xf0 != 0 {
            let code = (config >> 4 & 15) as usize;
            self.schedule_filter(source, code, now);
            return (0, false);
        }
        self.accept_edge(source, level)
    }

    fn schedule_filter(&mut self, source: usize, code: usize, now: Tick) {
        let (period, n) = [
            (0, 0),
            (1, 2),
            (1, 4),
            (1, 8),
            (2, 6),
            (2, 8),
            (4, 6),
            (4, 8),
            (8, 6),
            (8, 8),
            (16, 5),
            (16, 6),
            (16, 8),
            (32, 5),
            (32, 6),
            (32, 8),
        ][code];
        let ckd = if code < 4 {
            0
        } else {
            self.get(reg::CR1) >> 8 & 3
        };
        let period = (period << ckd) * self.divider;
        let multiplier = self.multiplier;
        let due = &mut self.filter_due.get_or_insert_with(Default::default)[source];
        if *due == 0 {
            *due = (now.0.saturating_mul(multiplier) / period + n)
                .saturating_mul(period)
                .div_ceil(multiplier);
        }
    }
    /// ETR, BKIN and BKIN2 are independent of CCxS.
    pub fn uses_aux(&self, pin: usize) -> bool {
        if matches!(pin, 1 | 2) && self.route_register(0x5c + pin as u32 * 4) & 1 == 0 {
            return false;
        }
        match pin {
            0 => self.listens(4) & PAD != 0,
            1 => self.get(reg::BDTR) & 0x1000 != 0,
            2 => self.get(reg::BDTR) & 0x1000000 != 0,
            _ => false,
        }
    }
    /// Sample a routed ETR (0), BKIN (1) or BKIN2 (2).
    pub fn sample_aux(&mut self, pin: usize, high: bool, now: Tick) -> bool {
        if !self.enabled || !self.uses_aux(pin) {
            return false;
        }
        if pin == 0 {
            return self.sample_etr(0, high, now);
        }
        let bd = self.get(reg::BDTR);
        let high = high ^ (self.route_register(0x5c + pin as u32 * 4) & 512 != 0);
        let (active, code) = match pin {
            1 => (high == (bd & 0x2000 != 0), bd >> 16 & 15),
            _ => (high == (bd & 0x2000000 != 0), bd >> 20 & 15),
        };
        let mut combined = active;
        let bit = 1 << pin;
        if active || self.bridge.is_some() {
            let b = self.bridge.get_or_insert_with(Default::default);
            b.pad_break = (b.pad_break & !bit) | (u8::from(active) << pin);
            combined |= b.internal_break & bit != 0;
        }
        self.sample_combined(pin, combined, code, now)
    }
    fn etr_level(&mut self, source: usize, high: bool) -> bool {
        let polarity = self.get(reg::SMCR) & 0x8000 != 0;
        let levels = &mut self.bridge.get_or_insert_with(Default::default).etr;
        levels[source] = high;
        (levels[0] || levels[1]) ^ polarity
    }
    /// Sample the pad (0) or the on-chip signals (1) of ETR.
    pub(super) fn sample_etr(&mut self, source: usize, high: bool, now: Tick) -> bool {
        let active = self.etr_level(source, high);
        if !self.enabled {
            self.bridge.as_mut().unwrap().aux[0] = active;
            return false;
        }
        let code = self.get(reg::SMCR) >> 8 & 15;
        self.sample_combined(0, active, code, now)
    }
    /// A new selection presents its level without an edge.
    pub(super) fn prime_signal(&mut self, input: usize, level: bool) {
        match input {
            0..=3 => self.prime_input(input, level),
            4 => {
                self.cancel_filter(4);
                self.bridge.get_or_insert_with(Default::default).etr[0] = false;
                let active = self.etr_level(1, level);
                self.bridge.as_mut().unwrap().aux[0] = active;
                self.hold_references();
            }
            _ => {
                self.bridge.get_or_insert_with(Default::default).ocref_clr = level;
                self.hold_references();
            }
        }
    }
    fn hold_references(&mut self) {
        if self.reference_clear() {
            let clear = self.clear_channels();
            self.bridge.as_mut().unwrap().cleared |= clear;
        }
    }
    pub(super) fn sample_ocref_clear(&mut self, level: bool, now: Tick) {
        self.sync(now);
        let before = std::array::from_fn(|i| self.reference(i));
        self.prime_signal(5, level);
        if self.get(reg::BDTR) & 255 != 0 {
            self.bridge_edges(before, false);
        }
    }
    /// Comparator polarity is applied before the wired break sources reach the filter.
    pub fn analog_break(&mut self, cmp: u32, df: u32, now: Tick) -> bool {
        if !self.enabled || self.bridge.is_none() {
            return false;
        }
        let bd = self.get(reg::BDTR);
        let mut changed = false;
        for pin in 1..=2 {
            let r = self.route_register(0x5c + 4 * pin as u32);
            let bit = 1 << pin;
            let (enable, polarity, code) = if pin == 1 {
                (4096, 8192, bd >> 16 & 15)
            } else {
                (1 << 24, 1 << 25, bd >> 20 & 15)
            };
            let high = if bd & polarity != 0 { cmp } else { !cmp };
            let active = bd & enable != 0
                && (((high << 1) ^ (r >> 9)) & r & 6 != 0
                    || r & 256 != 0 && df & (1 << (pin - 1)) != 0);
            let b = self.bridge.as_mut().unwrap();
            if !active && b.internal_break & bit == 0 {
                continue;
            }
            b.internal_break = (b.internal_break & !bit) | (u8::from(active) << pin);
            let combined = active || r & 1 != 0 && b.pad_break & bit != 0;
            changed |= self.sample_combined(pin, combined, code, now);
        }
        changed
    }
    fn sample_combined(&mut self, pin: usize, active: bool, code: u32, now: Tick) -> bool {
        if self.filter_due.is_none() && active == self.bridge.as_ref().is_some_and(|b| b.aux[pin]) {
            return false;
        }
        self.sync(now);
        if active == self.bridge.as_ref().is_some_and(|b| b.aux[pin]) {
            self.cancel_filter(pin + 4);
        } else if code != 0 {
            self.schedule_filter(pin + 4, code as usize, now);
        } else {
            self.accept_aux(pin, active);
        }
        true
    }
    fn accept_aux(&mut self, pin: usize, active: bool) {
        let sm = self.get(reg::SMCR);
        let clear = if pin == 0 && active && self.clears_from_etr() {
            self.clear_channels()
        } else {
            0
        };
        let before = if clear != 0 {
            Some(std::array::from_fn(|i| self.reference(i)))
        } else {
            None
        };
        let b = self.bridge.get_or_insert_with(Default::default);
        b.aux[pin] = active;
        if pin != 0 {
            if active {
                self.break_request(pin);
                self.set(reg::BDTR, self.get(reg::BDTR) & !0x8000);
                self.set(
                    reg::SR,
                    self.get(reg::SR) | if pin == 1 { 128 } else { 256 },
                );
            } else {
                self.disarm_break(pin);
            }
            return;
        }
        if active {
            b.etr_phase = (b.etr_phase + 1) & ((1 << (sm >> 12 & 3)) - 1);
            if b.etr_phase != 0 {
                return;
            }
            b.cleared |= clear;
            if let Some(before) = before {
                self.bridge_edges(before, false);
            }
            if sm & 0x4000 != 0
                && (self.sms() != 5
                    || self
                        .trigger_pin()
                        .is_some_and(|i| self.ti_levels[i] ^ self.inverted(i)))
            {
                self.external_tick();
            }
        }
        if self.sms() >= 4 && self.ts() == 7 {
            self.trigger(active);
        }
    }
    /// RM0444 table 117. Only a disarm request releases a latched open drain.
    pub fn drives_break(&self, pin: usize) -> bool {
        self.bridge
            .as_ref()
            .is_some_and(|b| pin != 0 && b.breaks & (1 << pin) != 0)
    }
    pub(super) fn break_request(&mut self, pin: usize) {
        let bd = self.get(reg::BDTR);
        let polarity = if pin == 1 { 1 << 13 } else { 1 << 25 };
        if bd & (1 << (27 + pin)) != 0
            && bd & (1 << (25 + pin)) == 0
            && self.uses_aux(pin)
            && (bd & polarity != 0) == (self.route_register(0x5c + pin as u32 * 4) & 512 != 0)
        {
            self.bridge.get_or_insert_with(Default::default).breaks |= 1 << pin;
        }
    }
    pub(super) fn disarm_break(&mut self, pin: usize) {
        let bd = self.get(reg::BDTR);
        let disarm = 1 << (25 + pin);
        if bd & disarm == 0 {
            return;
        }
        let b = self.bridge.get_or_insert_with(Default::default);
        if bd & 0x8000 == 0 && bd & (1 << (27 + pin)) != 0 {
            b.breaks &= !(1 << pin);
        }
        if !b.aux[pin] || bd & 0x8000 != 0 {
            self.set(reg::BDTR, bd & !disarm);
        }
    }
    pub(super) fn broken(&self) -> bool {
        self.bridge.as_ref().is_some_and(|b| {
            b.breaks & 6 != 0
                || b.breaks & 1 != 0 && self.get(reg::BDTR) & 0x1000 != 0
                || (1..=2)
                    .any(|p| b.aux[p] && (self.uses_aux(p) || b.internal_break & (1 << p) != 0))
        })
    }
    pub(super) fn cancel_filter(&mut self, source: usize) {
        if let Some(due) = self.filter_due.as_mut() {
            due[source] = 0;
            if **due == [0; 7] {
                self.filter_due = None;
            }
        }
    }

    /// Input sampling continues while the counter is stopped or externally clocked.
    pub fn filter_deadline(&self) -> Option<Tick> {
        if !self.enabled {
            return None;
        }
        self.filter_due
            .as_ref()?
            .iter()
            .copied()
            .filter(|&d| d != 0)
            .min()
            .map(Tick)
    }

    pub(super) fn sync_filtered(&mut self, now: Tick) -> bool {
        if !self.enabled {
            self.resume_clock(now);
            return false;
        }
        let mut changed = false;
        while let Some(due) = self.filter_deadline().filter(|&d| d <= now) {
            self.sync_counter(due);
            for i in 0..7 {
                if self.filter_due.as_ref().is_some_and(|d| d[i] == due.0) {
                    self.cancel_filter(i);
                    if i < 4 {
                        self.accept_edge(i, !self.ti_levels[i]);
                    } else {
                        let pin = i - 4;
                        self.accept_aux(pin, !self.bridge.as_ref().is_some_and(|b| b.aux[pin]));
                    }
                    changed = true;
                }
            }
        }
        self.sync_counter(now) || changed
    }

    fn accept_edge(&mut self, source: usize, level: bool) -> (u8, bool) {
        self.ti_levels[source] = level;
        if !self.enabled {
            return (0, false);
        }
        let mut changed = self.capture_channels(Some(source), level);
        // Every TI1F edge is a pulse on TRC (RM0383 §12.3.18).
        if source == 0 && self.ts() == 4 {
            changed |= self.capture_channels(None, true);
        }
        let reset = self.slave_edge(source, level);
        (changed, reset)
    }

    pub(super) fn capture_channels(&mut self, pin: Option<usize>, level: bool) -> u8 {
        let mut changed = 0;
        for ch in 0..self.id.capabilities().channels as usize {
            if !match pin {
                Some(source) => self.input_source(ch) == Some(source),
                None => self.trc(ch),
            } {
                continue;
            }
            // CCxP selects edges of TIxFP, not of TRC.
            let polarity = if pin.is_some() {
                self.get(reg::CCER) >> (ch * 4) & 0xa
            } else {
                0
            };
            let selected = match polarity {
                0 => level,
                2 => !level,
                0xa => true,
                _ => false,
            };
            if selected {
                self.ic_prescaler[ch] += 1;
                let ccmr = self.get(if ch < 2 { reg::CCMR1 } else { reg::CCMR2 });
                let divisor = 1 << (ccmr >> ((ch % 2) * 8 + 2) & 3);
                if self.ic_prescaler[ch] >= divisor {
                    self.ic_prescaler[ch] = 0;
                    self.force_capture(ch);
                    changed |= 1 << ch;
                }
            }
        }
        changed
    }

    pub(super) fn force_capture(&mut self, ch: usize) {
        let flag = 1 << (ch + 1);
        let mut sr = self.get(reg::SR);
        if sr & flag != 0 {
            sr |= 1 << (ch + 9);
        }
        self.set(reg::CCR1 + ch as u32 * 4, self.get(reg::CNT));
        self.set(reg::SR, sr | flag);
    }

    pub(super) fn capture_unsupported(&self) -> Option<&'static str> {
        if (0..self.id.capabilities().channels as usize).any(|ch| {
            let (option, select) = (self.get(reg::OR), self.input_route(ch));
            self.id.signals(ch, option, select) == 0
                && self.id.linked_input(ch, option, select).is_none()
                && !self.id.internal_input(ch, select)
        }) {
            return Some("unsupported: TIM reserved input selection");
        }
        for ch in 0..self.id.capabilities().channels as usize {
            if self.get(reg::CCER) & (1 << (ch * 4)) == 0 {
                continue;
            }
            let ccmr = self.get(if ch < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((ch % 2) * 8);
            if ccmr & 3 == 3 && self.ts() != 4 && self.itr().is_none() && !self.external_itr() {
                return Some("unsupported: TIM TRC input capture");
            }
            if ccmr & 3 == 2 && (ch ^ 1) >= self.id.capabilities().channels as usize {
                return Some("unsupported: TIM indirect input without neighbour TI");
            }
            if ccmr & 3 != 0 && self.get(reg::CCER) >> (ch * 4) & 0xa == 8 {
                return Some("unsupported: TIM reserved input polarity");
            }
        }
        None
    }
}
