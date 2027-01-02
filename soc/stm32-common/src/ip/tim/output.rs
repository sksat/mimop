//! Output reference, output stage, and transition deadline (RM0383 §§12–14).
use super::{Tim, TimInstance, reg};
use mimop::time::Tick;

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Bridge {
    pub(super) extra: super::extended::Extended,
    pub(super) until: [u64; 4],
    pub(super) written: bool,
    modes: [u32; 4],
    enables: u32,
    pub(super) xor_pads: [bool; 3],
    pub(super) gate: bool,
    pub(super) triggered: bool,
    pub(super) cleared: u8,
    // Channels that OCxFE holds at the compare level until the update.
    pub(super) forced: u8,
    pub(super) aux: [bool; 3],
    // ETR combines the pad and the on-chip signals before the filter.
    pub(super) etr: [bool; 2],
    pub(super) ocref_clr: bool,
    // Bit 0 holds system break. Bits 1 and 2 drive the bidirectional pads.
    pub(super) breaks: u8,
    pub(super) pad_break: u8,
    pub(super) internal_break: u8,
    pub(super) etr_phase: u8,
}
impl<I: TimInstance> Tim<I> {
    pub(super) fn locked(&self, offset: u32) -> u32 {
        let level = self.get(reg::BDTR) >> 8 & 3;
        match offset {
            reg::BDTR if self.bridge.as_ref().is_some_and(|b| b.written) => match level {
                0 => 0x300,
                1 => 0x33ff73ff,
                _ => 0x33ff7fff,
            },
            reg::CR2 if level > 0 => 0x5_7f00,
            // Channels 5 and 6 are always outputs.
            reg::CCER if level >= 2 => (0..6)
                .filter(|&i| i >= 4 || self.output_mode(i))
                .fold(0, |mask, i| mask | (10 << (4 * i))),
            reg::CCMR3 if level == 3 => 0x0101_7878,
            reg::CCMR1 | reg::CCMR2 if level == 3 => (0..2)
                .filter(|&i| self.get(offset) >> (i * 8) & 3 == 0)
                .fold(0, |mask, i| mask | (0x10078 << (8 * i))),
            _ => 0,
        }
    }

    pub(super) fn transfer_controls(&mut self) {
        if self.get(reg::CR2) & 1 != 0 {
            let modes = std::array::from_fn(|i| self.programmed_mode(i));
            let enables = self.get(reg::CCER);
            let bridge = self.bridge.get_or_insert_with(Default::default);
            bridge.modes = modes;
            bridge.enables = enables;
        }
        self.rebuild_ocref_mask();
    }
    pub(super) fn output_enables(&self) -> u32 {
        let bits = self.get(reg::CCER);
        if self.get(reg::CR2) & 1 != 0
            && let Some(b) = &self.bridge
        {
            let mask = self.id.capabilities().ccer & 0x444;
            let mask = mask | (mask >> 2);
            return bits & !mask | b.enables & mask;
        }
        bits
    }

    pub(super) fn rebuild_ocref_mask(&mut self) {
        self.compare_mask =
            (0..self.id.capabilities().channels as usize).fold(0, |mask, channel| {
                let ccmr = self.get(if channel < 2 { reg::CCMR1 } else { reg::CCMR2 });
                if ccmr >> ((channel % 2) * 8) & 3 == 0 {
                    mask | 1 << channel
                } else {
                    mask
                }
            });
        self.input_mask =
            ((1 << self.id.capabilities().channels as usize) - 1) & !self.compare_mask;
        self.stateful_ocref_mask =
            (0..self.id.capabilities().channels as usize).fold(0, |mask, channel| {
                let ccmr = self.get(if channel < 2 { reg::CCMR1 } else { reg::CCMR2 });
                let bits = ccmr >> ((channel % 2) * 8);
                if bits & 3 == 0 && matches!(self.channel_mode(channel), 1..=3) {
                    mask | 1 << channel
                } else {
                    mask
                }
            });
    }

    pub(super) fn channel_mode(&self, channel: usize) -> u32 {
        if channel >= 4 {
            let bits = self.extra().mode >> ((channel - 4) * 8);
            return (bits >> 4 & 7) | (bits >> 13 & 8);
        }
        if self.get(reg::CR2) & 1 != 0
            && self.id.capabilities().ccer & (4 << (4 * channel)) != 0
            && let Some(b) = &self.bridge
        {
            return b.modes[channel];
        }
        self.programmed_mode(channel)
    }
    fn programmed_mode(&self, channel: usize) -> u32 {
        let bits =
            self.get(if channel < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((channel % 2) * 8);
        (bits >> 4 & 7) | (bits >> 13 & 8)
    }
    fn output_mode(&self, channel: usize) -> bool {
        self.get(if channel < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((channel % 2) * 8) & 3 == 0
    }
    /// SMCR.OCCS, where present, chooses between OCREF_CLR and ETRF.
    pub(super) fn clears_from_etr(&self) -> bool {
        self.mask(reg::SMCR) & 8 == 0 || self.get(reg::SMCR) & 8 != 0
    }
    pub(super) fn reference_clear(&self) -> bool {
        self.bridge.as_ref().is_some_and(|b| {
            if self.clears_from_etr() {
                b.aux[0]
            } else {
                b.ocref_clr
            }
        })
    }
    /// Channels with OCxCE.
    pub(super) fn clear_channels(&self) -> u8 {
        if self.mask(reg::SMCR) & 0x8000 == 0 {
            return 0;
        }
        let bits = self.get(reg::CCMR1) | (self.get(reg::CCMR2) << 16);
        let extra = self.extra().mode;
        let clear = ((extra >> 7 & 1) << 4) | ((extra >> 15 & 1) << 5);
        (0..4).fold(clear as u8, |mask, ch| {
            if self.compare_mask & (1 << ch) != 0 && bits & (128 << (ch * 8)) != 0 {
                mask | (1 << ch)
            } else {
                mask
            }
        })
    }
    pub(super) fn reference(&self, channel: usize) -> bool {
        let mode = self.channel_mode(channel);
        if !matches!(mode, 4 | 5)
            && self
                .bridge
                .as_ref()
                .is_some_and(|b| b.cleared & (1 << channel) != 0)
        {
            return false;
        }
        if self.grouped(channel) && !self.reference(4) {
            return false;
        }
        let own = self.raw_reference(channel, mode);
        match mode {
            12 => own || self.raw_reference(channel ^ 1, self.channel_mode(channel ^ 1)),
            13 => own && self.raw_reference(channel ^ 1, self.channel_mode(channel ^ 1)),
            14 | 15 if self.get(reg::CR1) & 16 != 0 => {
                self.raw_reference(channel ^ 1, self.channel_mode(channel ^ 1))
            }
            _ => own,
        }
    }
    /// Outputs that a trigger forces (RM0383 §12.3.17). OCxFE needs one-pulse
    /// mode and acts only in PWM modes 1 and 2.
    pub(super) fn fast_channels(&self) -> u8 {
        if self.get(reg::CR1) & 8 == 0 {
            return 0;
        }
        (0..self.id.capabilities().channels as usize)
            .filter(|&i| {
                let ccmr = self.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 });
                ccmr >> ((i % 2) * 8) & 7 == 4 && matches!(self.channel_mode(i), 6 | 7)
            })
            .fold(0, |mask, i| mask | 1 << i)
    }
    fn forced(&self, channel: usize) -> bool {
        self.bridge
            .as_ref()
            .is_some_and(|b| b.forced & (1 << channel) != 0)
    }
    fn raw_reference(&self, channel: usize, mode: u32) -> bool {
        match mode {
            6 | 7 if self.forced(channel) => (self.get(reg::CR1) & 16 != 0) ^ (mode == 7),
            4 => false,
            5 => true,
            8 | 9 if !self.bridge.as_ref().is_some_and(|b| b.triggered) => {
                (self.get(reg::CR1) & 16 == 0) ^ (mode == 9)
            }
            6..=9 | 12..=15 => {
                let cnt = self.get(reg::CNT);
                let c = self.compare_value(channel);
                (cnt < c || cnt == c && self.get(reg::CR1) & 16 != 0) ^ (mode & 1 != 0)
            }
            _ if channel >= 4 => self.extra().reference[channel - 4],
            _ => self.ocref[channel],
        }
    }
    /// Pad routes 0..4 select CH1–4 and 4..7 select CH1N–3N.
    pub fn output(&self, route: usize) -> Option<bool> {
        let ch = route % 4;
        if route >= 7 || self.compare_mask & (1 << ch) == 0 {
            return None;
        }
        let n = route >= 4;
        let pair = self.output_enables() >> (4 * ch);
        let shift = 2 * usize::from(n);
        let enabled = pair & (1 << shift) != 0;
        let polarity = pair & (2 << shift) != 0;
        if !self.advanced {
            return (enabled && !n).then(|| self.reference(ch) ^ polarity);
        }
        let bdtr = self.get(reg::BDTR);
        if pair & 5 == 0 {
            return None;
        }
        if bdtr & 0x8000 == 0 {
            return (bdtr & 0x400 != 0 && (enabled || ch < 3))
                .then_some(self.get(reg::CR2) & (1 << (8 + ch * 2 + usize::from(n))) != 0);
        }
        if !enabled {
            return (bdtr & 0x800 != 0 && ch < 3).then_some(polarity);
        }
        let both = pair & 5 == 5;
        let blocked = both
            && bdtr & 255 != 0
            && self
                .bridge
                .as_ref()
                .is_some_and(|d| d.until[ch] > self.anchor.0);
        Some((!blocked && (self.reference(ch) ^ (both && n))) ^ polarity)
    }

    pub(super) fn bridge_edges(&mut self, before: [bool; 4], start: bool) {
        let code = u64::from(self.get(reg::BDTR) & 255);
        let cycles = match code {
            0..=127 => code,
            128..=191 => (64 + (code & 63)) * 2,
            192..=223 => (32 + (code & 31)) * 8,
            _ => (32 + (code & 31)) * 16,
        };
        let delay =
            ((cycles << (self.get(reg::CR1) >> 8 & 3)) * self.divider).div_ceil(self.multiplier);
        for (i, old) in before.into_iter().enumerate().take(3) {
            if self.output_enables() >> (4 * i) & 5 == 5 && (start || old != self.reference(i)) {
                self.bridge.get_or_insert_with(Default::default).until[i] =
                    self.anchor.0.saturating_add(delay);
            }
        }
    }

    pub(super) fn advance_bridge(&mut self, now: Tick) -> bool {
        // Only transitions within the longest possible dead time affect the final pad state.
        let mut changed = false;
        let start = Tick(now.0.saturating_sub(4032 * self.divider));
        if self.anchor < start {
            changed = self.advance_counter(start);
        }
        let routed = std::array::from_fn(|i| self.output_enables() >> (4 * i) & 5 == 5);
        while self.anchor < now {
            let next = self
                .transition_deadline(&routed, true)
                .map_or(now, |t| t.min(now));
            let before = std::array::from_fn(|i| self.reference(i));
            changed |= self.advance_counter(next);
            self.bridge_edges(before, false);
        }
        changed
    }

    pub(super) fn compare_reference(&mut self, channel: usize) {
        match self.channel_mode(channel) {
            1 => self.ocref[channel] = true,
            2 => self.ocref[channel] = false,
            3 => self.ocref[channel] = !self.ocref[channel],
            _ => {}
        }
    }
    /// Next transition of a routed channel. No work is done for unrouted timers.
    pub fn output_deadline(&self, routed: &[bool; 4]) -> Option<Tick> {
        if (0..3).any(|i| routed[i] && self.grouped(i)) {
            return self
                .extra_deadline(4)
                .into_iter()
                .chain(self.pad_deadline(routed))
                .min();
        }
        self.pad_deadline(routed)
    }
    fn pad_deadline(&self, routed: &[bool; 4]) -> Option<Tick> {
        if self
            .bridge
            .as_ref()
            .is_none_or(|b| b.cleared | b.forced == 0)
            && self.get(reg::CR1) & 0x70 == 0
            && self.get(reg::BDTR) == 0
            && self.counting()
            && self.get(reg::CNT) <= self.active_arr
            && self.get(reg::ARR) == self.active_arr
            && self.active_psc == self.get(reg::PSC)
        {
            let cnt = self.get(reg::CNT);
            let mut steps = u64::MAX;
            let mut simple = true;
            for (i, &pin) in routed.iter().enumerate() {
                if !pin
                    || self.compare_mask & (1 << i) == 0
                    || self.get(reg::CCER) & (1 << (4 * i)) == 0
                {
                    continue;
                }
                if !matches!(self.channel_mode(i), 6 | 7) || self.advanced {
                    simple = false;
                    break;
                }
                let c = self.active_ccr[i];
                let next = self.get(reg::CCR1 + 4 * i as u32);
                if next != c && (c == 0 || c > self.active_arr || next == 0) {
                    simple = false;
                    break;
                }
                if c > 0 && c <= self.active_arr {
                    steps = steps.min(if cnt < c {
                        u64::from(c - cnt)
                    } else {
                        u64::from(self.active_arr - cnt) + 1
                    });
                }
            }
            if simple {
                return if steps == u64::MAX {
                    None
                } else {
                    self.deadline_for_steps(steps).ok()
                };
            }
        }
        let edge = self.transition_deadline(routed, false);
        if let Some(dead) = &self.bridge
            && self.enabled
            && self.get(reg::BDTR) & 0x80ff > 0x8000
        {
            return dead
                .until
                .iter()
                .enumerate()
                .filter(|&(i, &d)| routed[i] && d > self.anchor.0)
                .map(|(_, &d)| Tick(d))
                .chain(edge)
                .min();
        }
        edge
    }
    pub(super) fn transition_deadline(&self, routed: &[bool; 4], internal: bool) -> Option<Tick> {
        let level = |t: &Self, i| {
            if internal {
                (t.compare_mask & (1u8 << i) != 0).then(|| t.reference(i))
            } else if t.output_enables() >> (4 * i) & 4 != 0 && t.get(reg::BDTR) & 0x8000 != 0 {
                Some(t.reference(i))
            } else {
                t.output(i)
            }
        };
        if !self.counting() {
            return None;
        }
        if self
            .bridge
            .as_ref()
            .is_some_and(|b| b.cleared != 0 && !b.aux[0] || b.forced != 0)
            && self.get(reg::CR1) & 2 == 0
        {
            return self.event_deadline(1);
        }
        let before: [Option<bool>; 4] = std::array::from_fn(|i| level(self, i));
        if !(0..self.id.capabilities().channels as usize).any(|i| routed[i] && before[i].is_some())
        {
            return None;
        }
        // With stable PWM shadows, each driven channel changes at either its
        // compare match or the next counter wrap. No timer copy is needed.
        if self.get(reg::CR1) & 0x70 == 0
            && !self.preload_pending()
            && self.get(reg::CNT) <= self.active_arr
        {
            let cnt = self.get(reg::CNT) as u64;
            let arr = self.active_arr as u64;
            let mut steps = None;
            let mut all_simple = true;
            for i in 0..self.id.capabilities().channels as usize {
                if !routed[i] || before[i].is_none() {
                    continue;
                }
                let c = self.active_ccr[i] as u64;
                if !matches!(self.channel_mode(i), 6 | 7)
                    || c == 0
                    || c > arr
                    || (!internal && self.advanced && self.get(reg::BDTR) & (1 << 15) == 0)
                {
                    all_simple = false;
                    break;
                }
                let next = if c > cnt { c - cnt } else { arr - cnt + 1 };
                steps = Some(steps.map_or(next, |old: u64| old.min(next)));
            }
            if all_simple && let Some(steps) = steps {
                return self.deadline_for_steps(steps).ok();
            }
        }
        if self.get(reg::CR1) & 0x70 == 0
            && !self.preload_pending()
            && self.get(reg::CNT) <= self.active_arr
            && !(0..self.id.capabilities().channels as usize).any(|i| {
                if !routed[i] || before[i].is_none() {
                    return false;
                }
                match self.channel_mode(i) {
                    1 => !self.ocref[i] && self.active_ccr[i] <= self.active_arr,
                    2 => self.ocref[i] && self.active_ccr[i] <= self.active_arr,
                    3 => self.active_ccr[i] <= self.active_arr,
                    8 | 9 | 12..=15 => true,
                    6 | 7 => self.active_ccr[i] > 0 && self.active_ccr[i] <= self.active_arr,
                    _ => false,
                }
            })
        {
            return None;
        }
        let mut future = self.clone();
        // One preload transfer and at most 256 repetition periods can change
        // future behavior. Each period has at most four compare segments plus
        // an update, so 2048 candidate events cover the transient and a full
        // stable period. After that, no later edge can appear without a write.
        for _ in 0..2048 {
            let cnt = future.get(reg::CNT) as u64;
            let arr = future.active_arr as u64;
            let mut steps = if future.get(reg::CR1) & 0x70 != 0 {
                future.boundary()
            } else if cnt > arr {
                future.id.capabilities().width() as u64 - cnt + 1
            } else {
                arr - cnt + 1
            };
            for (i, &route) in routed
                .iter()
                .enumerate()
                .take(future.id.capabilities().channels as usize)
            {
                if (route && level(&future, i).is_some()
                    || routed[i ^ 1] && future.channel_mode(i ^ 1) >= 12)
                    && let Some(d) = if future.get(reg::CR1) & 0x70 != 0 {
                        future.matches_in_cycle(i).into_iter().flatten().min()
                    } else {
                        future.steps_to_compare(i)
                    }
                {
                    steps = steps.min(d);
                }
            }
            let due = future.deadline_for_steps(steps).ok()?;
            future.advance_counter(due);
            if (0..future.id.capabilities().channels as usize)
                .any(|i| routed[i] && level(&future, i) != before[i])
            {
                return Some(due);
            }
            if future.get(reg::CR1) & 1 == 0 {
                return None;
            }
        }
        None
    }
}
