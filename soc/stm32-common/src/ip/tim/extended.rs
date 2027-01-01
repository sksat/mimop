//! RM0433 §38.4. Channels 5 and 6 have no capture input or independent DMA request.
use super::{Tim, TimInstance, reg::*};
use mimop::time::Tick;

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Extended {
    pub(super) mode: u32,
    pub(super) programmed: [u32; 2],
    pub(super) active: [u32; 2],
    pub(super) reference: [bool; 2],
}
impl<I: TimInstance> Tim<I> {
    pub(super) fn six_channels(&self) -> bool {
        self.id.capabilities().cr2 & (15 << 20) != 0
    }
    pub(super) fn extra(&self) -> &Extended {
        static RESET: Extended = Extended {
            mode: 0,
            programmed: [0; 2],
            active: [0; 2],
            reference: [false; 2],
        };
        self.bridge.as_ref().map_or(&RESET, |b| &b.extra)
    }
    pub(super) fn extra_write(&mut self, off: u32, value: u32, lanes: u32) -> Option<&'static str> {
        let n = super::merge(
            self.peek(off),
            value,
            lanes,
            self.mask(off) & !self.locked(off),
        );
        let e = &mut self.bridge.get_or_insert_with(Default::default).extra;
        if off == CCMR3 {
            e.mode = n;
        } else {
            e.programmed[((off - CCR5) / 4) as usize] = n;
        }
        for i in 0..2 {
            if e.mode & (8 << (8 * i)) == 0 {
                e.active[i] = e.programmed[i];
            }
        }
        if (4..6).any(|ch| matches!(self.channel_mode(ch), 10 | 11)) {
            return Some("unsupported: TIM reserved OCxM");
        }
        None
    }
    pub(super) fn compare_value(&self, ch: usize) -> u32 {
        if ch < 4 {
            self.active_ccr[ch]
        } else {
            self.extra().active[ch - 4] & 65535
        }
    }
    pub(super) fn grouped(&self, ch: usize) -> bool {
        ch < 3
            && self
                .bridge
                .as_ref()
                .is_some_and(|b| b.extra.active[0] & (1 << (29 + ch)) != 0)
    }
    pub(super) fn extra_hits(&mut self, ch: usize, hits: u64, flag: bool) {
        if flag {
            self.set(SR, self.get(SR) | (1 << (ch + 12)));
        }
        if hits == 0 {
            return;
        }
        let mode = self.channel_mode(ch);
        if let Some(b) = self.bridge.as_mut() {
            let r = &mut b.extra.reference[ch - 4];
            match mode {
                1 => *r = true,
                2 => *r = false,
                3 => *r ^= hits & 1 != 0,
                _ => {}
            }
        }
    }
    pub(super) fn extra_deadline(&self, ch: usize) -> Option<Tick> {
        if !self.counting() {
            return None;
        }
        let mut next = u64::MAX;
        for i in [ch, ch ^ 1] {
            if i != ch && self.channel_mode(ch) < 12 {
                continue;
            }
            let mode = self.channel_mode(i);
            let c = self.compare_value(i);
            if !matches!(mode,1..=3|6..=9|12..=15) || c > self.active_arr {
                continue;
            }
            if self.get(CR1) & 0x70 != 0 {
                if let Some(d) = self.matches_in_cycle(i).into_iter().flatten().min() {
                    next = next.min(d);
                }
            } else if let Some(d) = self.steps_to_compare(i) {
                next = next.min(d);
            }
            if mode >= 6 {
                next = next.min(if self.get(CR1) & 0x70 != 0 {
                    self.boundary()
                } else {
                    u64::from(self.active_arr.saturating_sub(self.get(CNT))) + 1
                });
            }
        }
        if self.preload_pending() {
            next = next.min(self.steps_to_update());
        }
        if next == u64::MAX {
            None
        } else {
            self.deadline_for_steps(next).ok()
        }
    }
}
