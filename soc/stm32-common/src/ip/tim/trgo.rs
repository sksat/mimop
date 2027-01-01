//! Internal signals before CCER polarity and output gating (RM0383 §13.4.2).
use super::{Tim, TimInstance, reg::*};
use mimop::time::Tick;

/// Selected EXTI11 pad edge, independent of IMR and EMR.
pub fn pad_edge(old: bool, new: bool) -> u32 {
    match (old, new) {
        (false, true) => 1,
        (true, false) => 2,
        _ => 0,
    }
}

/// ADC trigger mux. Timer and channel indices are zero-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Master output.
    Trgo(usize),
    /// Second master output on six-channel timers.
    Trgo2(usize),
    /// OCxREF or input capture.
    Cc(usize, usize),
    /// Selected line 11 pad.
    Exti11,
    /// Low-power timer output.
    Lptim(usize),
    /// HRTIM ADC trigger index.
    Hrtim(usize),
}

const TRGO2: usize = 6;

impl Source {
    /// Timer index and optional CC channel (None selects TRGO).
    pub fn timer(self) -> Option<(usize, Option<usize>)> {
        match self {
            Self::Trgo(i) => Some((i, None)),
            Self::Trgo2(i) => Some((i, Some(TRGO2))),
            Self::Cc(i, ch) => Some((i, Some(ch))),
            Self::Exti11 | Self::Lptim(_) | Self::Hrtim(_) => None,
        }
    }
    /// Edge mask in ADC EXTEN positions.
    pub fn edges(self, i: usize, e: Edges) -> u32 {
        match self {
            Self::Trgo(t) if t == i => e.trgo(),
            Self::Trgo2(t) if t == i => e.mask(7),
            Self::Cc(t, ch) if t == i => e.cc(ch),
            _ => 0,
        }
    }
}

/// Edges at one scheduler tick. A one-clock pulse presents both edges at
/// that tick, so EXTEN=both accepts the pulse once.
#[derive(Default, Clone, Copy)]
pub struct Edges {
    rise: u8,
    fall: u8,
}

impl Edges {
    /// Master signal, bit 0 rising and bit 1 falling.
    pub fn trgo(self) -> u32 {
        self.mask(0)
    }
    /// Channel signal, bit 0 rising and bit 1 falling.
    pub fn cc(self, ch: usize) -> u32 {
        self.mask(ch + 1)
    }
    fn mask(self, bit: usize) -> u32 {
        u32::from((self.rise >> bit & 1) | ((self.fall >> bit & 1) << 1))
    }
}

impl<I: TimInstance> Tim<I> {
    fn mms(&self) -> usize {
        (self.get(CR2) >> 4 & 7) as usize
    }
    /// Earliest candidate for a subscribed signal. No pad route is needed.
    pub fn blanking(&self, ch: usize) -> (bool, Option<Tick>) {
        if ch == 4 && self.six_channels() {
            return (self.reference(ch), self.extra_deadline(ch));
        }
        if ch >= 4 {
            return (false, None);
        }
        (
            self.trigger_levels() & (2 << ch) != 0,
            self.trigger_deadline(Some(ch)),
        )
    }
    pub fn trigger_deadline(&self, channel: Option<usize>) -> Option<Tick> {
        let ch = match channel {
            Some(ch) if ch != TRGO2 => ch,
            _ => match if channel.is_none() {
                self.mms()
            } else {
                self.mms2()
            } {
                0 => return None,
                1 => {
                    return if self.get(CR1) & 8 != 0 {
                        self.next_event()
                    } else {
                        None
                    };
                }
                2 => return self.event_deadline(1),
                3 => return self.event_deadline(2),
                8 => return self.extra_deadline(4),
                9 | 11 => return self.extra_deadline(5),
                10 => 3,
                12 | 13 => {
                    return self
                        .trigger_deadline(Some(3))
                        .into_iter()
                        .chain(self.extra_deadline(5))
                        .min();
                }
                14 | 15 => {
                    return self
                        .extra_deadline(4)
                        .into_iter()
                        .chain(self.extra_deadline(5))
                        .min();
                }
                m => m - 4,
            },
        };
        if self.compare_mask & (1 << ch) == 0 {
            return None;
        }
        let due = self.transition_deadline(&std::array::from_fn(|i| i == ch), true);
        if self.grouped(ch) {
            due.into_iter().chain(self.extra_deadline(4)).min()
        } else {
            due
        }
    }
    fn mms2(&self) -> usize {
        (self.get(CR2) >> 20 & 15) as usize
    }
    /// Snapshot immediately before a timer transition.
    pub fn trigger_levels(&self) -> u8 {
        let refs = (0..4).fold(0u8, |bits, ch| {
            if self.compare_mask & (1 << ch) != 0 && self.reference(ch) {
                bits | 1 << ch
            } else {
                bits
            }
        });
        let master = match self.mms() {
            1 => self.get(CR1) & 1 != 0 && (self.sms() != 5 || self.internal_clock()),
            m @ 4..=7 => refs & (1 << (m - 4)) != 0,
            _ => false,
        };
        let mut levels = refs << 1 | u8::from(master);
        if self.six_channels() {
            levels |= u8::from(self.reference(4)) << 5 | u8::from(self.reference(5)) << 6;
            let high = match self.mms2() {
                1 => self.get(CR1) & 1 != 0 && (self.sms() != 5 || self.internal_clock()),
                m @ 4..=9 => levels & (1 << (m - 3)) != 0,
                _ => false,
            };
            levels |= u8::from(high) << 7;
        }
        levels
    }
    pub(super) fn edges(&self, before: u8, flags: u32, reset: bool) -> Edges {
        let after = self.trigger_levels();
        let master = match self.mms() {
            0 => reset,
            2 => flags & 1 != 0,
            3 => flags & 2 != 0,
            _ => false,
        };
        let mut pulses = (flags as u8 & (self.input_mask << 1)) | u8::from(master);
        if self.six_channels() {
            let rise = !before & after;
            let fall = before & !after;
            let pulse = match self.mms2() {
                0 => reset,
                2 => flags & 1 != 0,
                3 => flags & 2 != 0,
                10 => (rise | fall) & 16 != 0,
                11 => (rise | fall) & 64 != 0,
                12 => rise & 80 != 0,
                13 => rise & 16 != 0 || fall & 64 != 0,
                14 => rise & 96 != 0,
                15 => rise & 32 != 0 || fall & 64 != 0,
                _ => false,
            };
            pulses |= u8::from(pulse) << 7;
        }
        Edges {
            rise: !before & after | pulses,
            fall: before & !after | pulses,
        }
    }
    /// Call at every subscribed deadline, just like sync_events for DMA.
    pub fn sync_edges(&mut self, now: Tick) -> (u32, Edges) {
        let before = self.trigger_levels();
        let flags = self.sync_events(now);
        (flags, self.edges(before, flags, false))
    }
    /// Apply EGR request suppression to updates, but not to reset TRGO.
    pub fn write_edges(&self, before: u8, offset: u32, written: u32) -> Edges {
        let events = if offset == EGR {
            written & self.mask(EGR)
        } else {
            0
        };
        let flags = if self.get(CR1) & 6 != 0 {
            events & !1
        } else {
            events
        };
        self.edges(before, flags, events & 1 != 0)
    }
    /// Captures do not require a flag transition or an enabled interrupt.
    pub fn capture_edges(&self, channels: u8) -> Edges {
        self.edges(self.trigger_levels(), u32::from(channels) << 1, false)
    }
    /// TI1FP1 reset can also transfer preloads and change references.
    pub fn input_edges(&mut self, source: usize, level: bool, now: Tick) -> Edges {
        self.sync(now);
        let before = self.trigger_levels();
        let (channels, reset) = self.sample_edges(source, level, now);
        let update = reset && self.get(CR1) & 6 == 0;
        self.edges(before, u32::from(channels) << 1 | u32::from(update), reset)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ip::tim::TestTimId;

    fn timer(mms: u32) -> Tim<TestTimId> {
        let mut t = Tim::new(TestTimId::Two);
        t.set_clock(true, 1, Tick(0));
        for (r, v) in [(ARR, 9), (CCR1, 4), (CR2, mms << 4)] {
            assert_eq!(t.write(r, v, !0, Tick(0)), None);
        }
        t
    }
    fn write(t: &mut Tim<TestTimId>, r: u32, v: u32) -> Edges {
        let before = t.trigger_levels();
        assert_eq!(t.write(r, v, !0, Tick(0)), None);
        t.write_edges(before, r, v)
    }
    #[test]
    fn reset_enable_and_update_requests() {
        let mut t = timer(0);
        assert_eq!(write(&mut t, EGR, 1).trgo(), 3);
        let mut t = timer(1);
        assert_eq!(write(&mut t, CR1, 1).trgo(), 1);
        assert_eq!(write(&mut t, CR1, 1).trgo(), 0);
        assert_eq!(write(&mut t, CR1, 0).trgo(), 2);
        let mut t = timer(2);
        for cr in [0, 2, 4] {
            write(&mut t, CR1, cr);
            assert_eq!(write(&mut t, EGR, 1).trgo(), if cr == 0 { 3 } else { 0 });
        }
    }
    #[test]
    fn pulses_repeat_with_sticky_flags() {
        for (mode, first) in [(2, 10), (3, 4)] {
            let mut t = timer(mode);
            write(&mut t, CR1, 1);
            for tick in [first, first + 10, first + 20] {
                assert_eq!(t.trigger_deadline(None), Some(Tick(tick)));
                assert_eq!(t.sync_edges(Tick(tick)).1.trgo(), 3);
            }
        }
    }
    #[test]
    fn compare_pulse_and_capture_share_the_event_not_the_flag() {
        let mut t = timer(3);
        assert_eq!(write(&mut t, EGR, 2).cc(0), 0);
        write(&mut t, CCMR1, 1);
        write(&mut t, CCER, 1);
        for tick in [1, 3] {
            let edges = t.input_edges(0, true, Tick(tick));
            assert_eq!(edges.trgo(), 3);
            assert_eq!(edges.cc(0), 3);
            assert_eq!(t.input_edges(0, false, Tick(tick + 1)).cc(0), 0);
        }
    }
    #[test]
    fn one_pulse_stop_lowers_enable() {
        let mut t = timer(1);
        assert_eq!(write(&mut t, CR1, 9).trgo(), 1);
        assert_eq!(t.trigger_deadline(None), Some(Tick(10)));
        assert_eq!(t.sync_edges(Tick(10)).1.trgo(), 2);
        assert_eq!(t.trigger_deadline(None), None);
    }
    #[test]
    fn pwm_references_ignore_output_gates() {
        for ch in 0..4 {
            let mut t = timer(4 + ch);
            write(&mut t, CCR1 + 4 * ch, 4);
            write(&mut t, CCMR1 + 4 * (ch / 2), 0x60 << ((ch % 2) * 8));
            write(&mut t, CR1, 1);
            for (tick, edge) in [(4, 2), (10, 1), (14, 2)] {
                assert_eq!(t.trigger_deadline(None), Some(Tick(tick)));
                let edges = t.sync_edges(Tick(tick)).1;
                assert_eq!(edges.trgo(), edge);
                assert_eq!(edges.cc(ch as usize), edge);
            }
        }
    }
}
