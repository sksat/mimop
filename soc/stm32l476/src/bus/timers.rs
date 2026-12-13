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
impl Stm32l476Bus {
    pub(super) fn timer_enabled(&self, id: TimId) -> bool {
        let (en, bit) = id.gate();
        self.rcc.gate(en, bit)
    }
    pub fn tim(&self, id: TimId) -> &Tim {
        &self.tim[id.index()]
    }
    pub(super) fn timer_deadline(&self) -> Option<Tick> {
        let mut routes = [[false; 4]; TimId::ALL.len()];
        for &(port, pin, af, id, ch) in TIMERS {
            if self.alternate(port, pin, af) {
                routes[id.index()][ch] = true;
            }
        }
        self.tim
            .iter()
            .zip(routes)
            .flat_map(|(t, route)| {
                let mask = events(t);
                let due = if mask == 0 {
                    t.next_event()
                } else {
                    t.event_deadline(mask)
                };
                [due, t.output_deadline(&route)].into_iter().flatten()
            })
            .min()
    }
    pub(super) fn sync_timers(&mut self) {
        for (i, (t, req)) in self
            .tim
            .iter_mut()
            .zip(&mut self.timer_requests)
            .enumerate()
        {
            if events(t) == 0 {
                self.dirty.tim[i] |= t.sync(self.now);
            } else {
                let flags = t.sync_events(self.now);
                self.dirty.tim[i] |= flags != 0;
                *req |= pulses(t, flags);
            }
        }
    }
    pub(super) fn refresh_timers(&mut self) {
        self.dirty.tim.fill(true);
        for id in TimId::ALL {
            let i = id.index();
            self.tim[i].set_clock(
                self.timer_enabled(id),
                if id.gate().0 == APB2ENR {
                    self.rcc.apb2_timer_divider()
                } else {
                    self.rcc.timer_divider()
                },
                self.now,
            );
        }
        self.route_timers();
    }
    pub(super) fn write_timer(&mut self, id: TimId, off: u32, v: u32, lanes: u32) {
        let i = id.index();
        let t = &mut self.tim[i];
        self.dirty.tim[i] = true;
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
        self.route_timers();
    }
    pub(super) fn route_timers(&mut self) {
        self.deadline.set(None);
        // PA0..3 can each select either TIM2 or TIM5. Release stale drivers
        // before resolving the mux so table order cannot affect the pad.
        for &(p, pin, _, _, _) in TIMERS {
            self.gpio[p.index()].set_af_output(pin, None);
        }
        for &(p, pin, af, id, ch) in TIMERS {
            if self.alternate(p, pin, af) && self.timer_enabled(id) {
                let level = self.tim(id).output(ch);
                self.gpio[p.index()].set_af_output(pin, level);
            }
        }
        self.sample_timer_inputs();
        self.sample_exti(false);
    }
    fn sample_timer_inputs(&mut self) {
        // A TI may feed two capture channels. Sample each source once.
        let mut levels = [[false; 4]; TimId::ALL.len()];
        for &(p, pin, af, id, ch) in TIMERS {
            if self.tim(id).uses_input(ch) && self.alternate(p, pin, af) {
                levels[id.index()][ch] |= self.gpio(p).pad_levels() & (1 << pin) != 0;
            }
        }
        for (i, inputs) in levels.into_iter().enumerate() {
            let t = &mut self.tim[i];
            for (ch, high) in inputs.into_iter().enumerate() {
                if t.uses_input(ch) {
                    if self.power.stopped() {
                        t.prime_input(ch, high);
                        continue;
                    }
                    let captured = t.capture_events(ch, high, self.now);
                    self.dirty.tim[i] |= captured != 0;
                    self.timer_requests[i] |= pulses(t, u32::from(captured) << 1);
                }
            }
        }
    }
}
