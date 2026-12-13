use super::*;
use crate::{af::TIMERS, tim::reg::*};
const CCDS: u32 = 1 << 3;
const UDE_SHIFT: u32 = 8;
const UPDATE: u32 = 1;
const COMPARE: u32 = 0x1e;

fn requests(t: &Tim) -> u32 {
    (t.peek(DIER) >> UDE_SHIFT) & (UPDATE | COMPARE)
}
fn events(t: &Tim) -> u32 {
    let mask = requests(t);
    if mask != 0 && t.peek(CR2) & CCDS != 0 {
        UPDATE
    } else {
        mask
    }
}
fn pulses(t: &Tim, flags: u32) -> u8 {
    let mask = if t.peek(CR2) & CCDS != 0 && flags & UPDATE != 0 {
        UPDATE | COMPARE
    } else if t.peek(CR2) & CCDS != 0 {
        0
    } else {
        flags
    };
    (mask & requests(t)) as u8
}

#[derive(Clone, Copy, Default)]
pub(super) struct TimerSet(u16);
impl TimerSet {
    pub(super) const ALL: Self = Self((1 << TimId::ALL.len()) - 1);
    pub(super) fn insert(&mut self, id: TimId) {
        self.0 |= 1 << id.index();
    }
    pub(super) fn contains(self, id: TimId) -> bool {
        self.0 & (1 << id.index()) != 0
    }
}
impl Iterator for TimerSet {
    type Item = TimId;
    fn next(&mut self) -> Option<Self::Item> {
        if self.0 == 0 {
            return None;
        }
        let i = self.0.trailing_zeros() as usize;
        self.0 &= self.0 - 1;
        Some(TimId::ALL[i])
    }
}

#[derive(Clone, Default)]
pub(super) struct TimerCache {
    pub(super) enabled: TimerSet,
    pub(super) has_outputs: bool,
    pads: Vec<(PortId, usize, TimId, usize)>,
    outputs: [[bool; 4]; TimId::ALL.len()],
    inputs: Vec<(TimId, usize)>,
}

impl Stm32l476Bus {
    pub(super) fn timer_enabled(&self, id: TimId) -> bool {
        let (en, bit) = id.gate();
        self.rcc.gate(en, bit)
    }
    pub fn tim(&self, id: TimId) -> &Tim {
        &self.tim[id.index()]
    }
    pub(super) fn timer_deadline(&self) -> Option<Tick> {
        self.timer_cache
            .enabled
            .flat_map(|id| {
                let t = self.tim(id);
                let route = &self.timer_cache.outputs[id.index()];
                let mask = events(t);
                let due = if mask == 0 {
                    t.next_event()
                } else {
                    t.event_deadline(mask)
                };
                let output = if route.contains(&true) {
                    t.output_deadline(route)
                } else {
                    None
                };
                [due, output].into_iter().flatten()
            })
            .min()
    }
    pub(super) fn sync_timers(&mut self) {
        for id in self.timer_cache.enabled {
            let i = id.index();
            let t = &mut self.tim[i];
            let changed = if events(t) == 0 {
                t.sync(self.now)
            } else {
                let flags = t.sync_events(self.now);
                self.timer_requests[i] |= pulses(t, flags);
                flags != 0
            };
            if changed && t.peek(DIER) & 0xff != 0 {
                self.dirty.tim.insert(id);
            }
        }
    }
    pub(super) fn rebuild_timer_cache(&mut self) {
        self.timer_cache.enabled = TimerSet::default();
        for id in TimId::ALL {
            if self.timer_enabled(id) {
                self.timer_cache.enabled.insert(id);
            }
        }
        self.cache_timer_routes();
        self.rebuild_timer_inputs();
    }
    pub(super) fn rebuild_timer_inputs(&mut self) {
        self.timer_cache.inputs.clear();
        // Gated captures still track TI levels to avoid a false edge on resume.
        for id in TimId::ALL {
            for ch in 0..4 {
                if self.tim(id).uses_input(ch) {
                    self.timer_cache.inputs.push((id, ch));
                }
            }
        }
    }
    pub(super) fn rebuild_timer_routes(&mut self) {
        // Release the old mux before another timer takes ownership of a pad.
        for (p, pin, _, _) in self.timer_cache.pads.drain(..) {
            self.gpio[p.index()].set_af_output(pin, None);
        }
        self.cache_timer_routes();
    }
    fn cache_timer_routes(&mut self) {
        self.timer_cache.pads.clear();
        self.timer_cache.has_outputs = false;
        self.timer_cache.outputs.fill([false; 4]);
        for &(p, pin, af, id, ch) in TIMERS {
            if self.alternate(p, pin, af) {
                self.timer_cache.pads.push((p, pin, id, ch));
                if self.timer_cache.enabled.contains(id) {
                    self.timer_cache.has_outputs = true;
                    self.timer_cache.outputs[id.index()][ch] = true;
                }
            }
        }
    }
    pub(super) fn refresh_timers(&mut self) {
        let old = self.timer_cache.enabled;
        self.timer_cache.enabled = TimerSet::default();
        for id in TimId::ALL {
            let enabled = self.timer_enabled(id);
            if enabled {
                self.timer_cache.enabled.insert(id);
            }
            if old.contains(id) != enabled {
                self.dirty.tim.insert(id);
            } else if !enabled {
                continue;
            }
            self.tim[id.index()].set_clock(
                enabled,
                if id.gate().0 == APB2ENR {
                    self.rcc.apb2_timer_divider()
                } else {
                    self.rcc.timer_divider()
                },
                self.now,
            );
        }
    }
    pub(super) fn write_timer(&mut self, id: TimId, off: u32, v: u32, lanes: u32) {
        let i = id.index();
        let t = &mut self.tim[i];
        self.dirty.tim.insert(id);
        if let Some(reason) = t.write(off, v, lanes, self.now) {
            self.unsupported = Some(format!("STM32L476 TIM{} {reason}", id.number()));
        }
        if off == EGR {
            const UDIS: u32 = 1 << 1;
            const URS: u32 = 1 << 2;
            let flags = v
                & lanes
                & if t.peek(CR1) & (UDIS | URS) == 0 {
                    UPDATE | COMPARE
                } else {
                    COMPARE
                };
            self.timer_requests[i] |= pulses(t, flags);
        }
        if matches!(off, CCMR1 | CCMR2 | CCER | SMCR) {
            self.rebuild_timer_inputs();
        }
        self.route_timers();
    }
    pub(super) fn route_timers(&mut self) {
        self.deadline.set(None);
        for &(p, pin, id, ch) in &self.timer_cache.pads {
            if self.timer_cache.enabled.contains(id) {
                let level = self.tim(id).output(ch);
                self.gpio[p.index()].set_af_output(pin, level);
            }
        }
        if !self.timer_cache.inputs.is_empty() {
            self.sample_timer_inputs();
        }
        self.sample_exti(false);
    }
    fn sample_timer_inputs(&mut self) {
        // Multiple pads can feed one TI, and one TI can feed two channels.
        let mut levels = [[false; 4]; TimId::ALL.len()];
        for &(p, pin, id, ch) in &self.timer_cache.pads {
            levels[id.index()][ch] |= self.gpio(p).pad_levels() & (1 << pin) != 0;
        }
        for &(id, ch) in &self.timer_cache.inputs {
            let i = id.index();
            let high = levels[i][ch];
            let t = &mut self.tim[i];
            if self.power.stopped() || !self.timer_cache.enabled.contains(id) {
                t.prime_input(ch, high);
                continue;
            }
            let captured = t.capture_events(ch, high, self.now);
            if captured != 0 {
                self.dirty.tim.insert(id);
                self.timer_requests[i] |= pulses(t, u32::from(captured) << 1);
            }
        }
    }
}
