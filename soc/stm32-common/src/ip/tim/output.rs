//! Output reference, output stage, and transition deadline (RM0383 §§12–14).
use super::{Tim, TimInstance, reg};
use mimop::time::Tick;

impl<I: TimInstance> Tim<I> {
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
                if bits & 3 == 0 && matches!((bits >> 4) & 7, 1..=3) {
                    mask | 1 << channel
                } else {
                    mask
                }
            });
    }

    pub(super) fn channel_mode(&self, channel: usize) -> u32 {
        self.get(if channel < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((channel % 2) * 8 + 4) & 7
    }
    fn output_mode(&self, channel: usize) -> bool {
        self.get(if channel < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((channel % 2) * 8) & 3 == 0
    }
    pub(super) fn reference(&self, channel: usize) -> bool {
        match self.channel_mode(channel) {
            4 => false,
            5 => true,
            mode @ (6 | 7) => {
                let cnt = self.get(reg::CNT);
                let c = self.active_ccr[channel];
                (cnt < c || cnt == c && self.get(reg::CR1) & 16 != 0) ^ (mode == 7)
            }
            _ => self.ocref[channel],
        }
    }
    /// Driven channel level, after polarity and TIM1 output control.
    pub fn output(&self, channel: usize) -> Option<bool> {
        if channel >= self.id.capabilities().channels as usize || !self.output_mode(channel) {
            return None;
        }
        let ccer = self.get(reg::CCER);
        let enabled = ccer & (1 << (channel * 4)) != 0;
        let polarity = ccer & (1 << (channel * 4 + 1)) != 0;
        if !self.id.capabilities().advanced {
            return enabled.then_some(self.reference(channel) ^ polarity);
        }
        if !enabled {
            return None;
        }
        let bdtr = self.get(reg::BDTR);
        if bdtr & (1 << 15) == 0 {
            return (bdtr & (1 << 10) != 0)
                .then_some(self.get(reg::CR2) & (1 << (8 + channel * 2)) != 0);
        }
        if enabled {
            Some(self.reference(channel) ^ polarity)
        } else {
            (bdtr & (1 << 11) != 0).then_some(polarity)
        }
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
        self.transition_deadline(routed, false)
    }
    pub(super) fn transition_deadline(&self, routed: &[bool; 4], internal: bool) -> Option<Tick> {
        let level = |t: &Self, i| {
            if internal {
                (t.compare_mask & (1u8 << i) != 0).then(|| t.reference(i))
            } else {
                t.output(i)
            }
        };
        if !self.enabled || self.get(reg::CR1) & 1 == 0 || self.active_arr == 0 {
            return None;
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
                    || (!internal
                        && self.id.capabilities().advanced
                        && self.get(reg::BDTR) & (1 << 15) == 0)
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
                if route
                    && level(&future, i).is_some()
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
            future.sync(due);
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
