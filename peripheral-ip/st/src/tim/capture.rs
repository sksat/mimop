//! Input capture state and edge selection (RM0383 §§12–14).
use super::{Tim, TimInstance, reg};
use essiun_core::time::Tick;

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

    /// SoC integration: whether a routed TI source affects capture or reset mode.
    pub fn uses_input(&self, source: usize) -> bool {
        (source == 0 && self.id.ti1_reset_mode() && self.get(reg::SMCR) & 0x77 == 0x54)
            || (0..self.id.capabilities().channels as usize)
                .any(|ch| self.input_source(ch) == Some(source))
    }

    /// SoC integration: seed a TI source in 0..4 before sampling routed edges.
    pub fn prime_input(&mut self, source: usize, level: bool) {
        self.ti_levels[source] = level;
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
        if self.input_mask == 0
            && !(source == 0 && self.id.ti1_reset_mode() && self.get(reg::SMCR) & 0x77 == 0x54)
        {
            return (0, false);
        }
        let old = self.ti_levels[source];
        self.ti_levels[source] = level;
        if old == level || !self.enabled {
            return (0, false);
        }
        self.sync(now);
        let mut changed = 0;
        let mut reset = false;
        for ch in 0..self.id.capabilities().channels as usize {
            if self.input_source(ch) != Some(source) {
                continue;
            }
            let polarity = self.get(reg::CCER) >> (ch * 4) & 0xa;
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
        if source == 0 && self.id.ti1_reset_mode() && self.get(reg::SMCR) & 0x77 == 0x54 {
            // RM0444 reset mode triggers on TI1FP1 after CC1P/CC1NP edge selection,
            // regardless of the capture channel's CC1S and CC1E settings.
            let polarity = self.get(reg::CCER) & 0xa;
            let active = match polarity {
                0 => level,
                2 => !level,
                0xa => true,
                _ => false,
            };
            if active {
                self.set(reg::CNT, 0);
                self.psc_phase = 0;
                self.hclk_phase = 0;
                self.set(reg::SR, self.get(reg::SR) | (1 << 6));
                self.update(true);
                reset = true;
            }
        }
        (changed, reset)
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
        if self.get(reg::CR2) & (1 << 7) != 0 {
            return Some("unsupported: TIM TI1S XOR input");
        }
        // TIM2 ITR1_RMP only feeds the slave-mode trigger, which is rejected on its own.
        // A TI remap matters only to a capture that reads the remapped TI.
        let remapped_source =
            self.id.capabilities().ti_remap.and_then(|(mask, source)| {
                (self.get(reg::OR) & mask != 0).then_some(source as usize)
            });
        if let Some(source) = remapped_source
            && (0..self.id.capabilities().channels as usize)
                .any(|ch| self.input_source(ch) == Some(source))
        {
            return Some("unsupported: TIM input remap");
        }
        for ch in 0..self.id.capabilities().channels as usize {
            if self.get(reg::CCER) & (1 << (ch * 4)) == 0 {
                continue;
            }
            let ccmr = self.get(if ch < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((ch % 2) * 8);
            if ccmr & 3 == 3 {
                return Some("unsupported: TIM TRC input capture");
            }
            if ccmr & 3 == 2 && (ch ^ 1) >= self.id.capabilities().channels as usize {
                return Some("unsupported: TIM indirect input without neighbour TI");
            }
            if ccmr & 3 != 0 {
                if ccmr & 0xf0 != 0 {
                    return Some("unsupported: TIM input filter");
                }
                if self.get(reg::CCER) >> (ch * 4) & 0xa == 8 {
                    return Some("unsupported: TIM reserved input polarity");
                }
            }
        }
        None
    }
}
