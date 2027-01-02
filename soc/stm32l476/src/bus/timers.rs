use super::*;
use mimop_stm32_common::ip::tim::trgo::Source;

// RM0351 Table 161 and §24.8.1. The last two filters have different trigger muxes.
fn filter_source(i: usize, sel: u32) -> Source {
    use Source::*;
    use TimId::*;
    match sel {
        0 => Trgo(One.index()),
        1 => Trgo2(One.index()),
        2 => Trgo(Eight.index()),
        3 if i == 3 => Trgo(Three.index()),
        3 => Trgo2(Eight.index()),
        4 if i == 3 => Cc(Sixteen.index(), 0),
        4 => Trgo(Four.index()),
        5 if i >= 2 => Trgo(Seven.index()),
        5 => Trgo(Six.index()),
        _ => Exti11,
    }
}

use crate::{
    af::TIMERS,
    tim::{reg::*, signal},
};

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
    pub(super) events: Deadlines<11>,
    pub(super) enabled: TimerSet,
    filters: TimerSet,
    pub(super) has_outputs: bool,
    pads: Vec<(PortId, usize, TimId, usize)>,
    outputs: [[bool; 4]; TimId::ALL.len()],
    inputs: Vec<(TimId, usize)>,
}

impl Stm32l476Bus {
    pub(super) fn refresh_filter_sources(&mut self) {
        let mut timers = TimerSet::default();
        if self.rcc.gate(0x60, 24) {
            for (i, sel) in self.dfsdm.triggers() {
                if let Some((t, _)) = filter_source(i, sel).timer() {
                    timers.insert(TimId::ALL[t]);
                }
            }
        }
        self.timer_cache.filters = timers;
    }
    pub(crate) fn core_lockup(&mut self) {
        if self.syscfg.read(0x1c) & 1 == 0 {
            return;
        }
        self.lockup_break = true;
        self.update_breaks();
    }
    /// RM0351 §9.2.8 (SYSCFG_CFGR2) connects the lockable sources. A failed HSE always breaks.
    pub(crate) fn update_breaks(&mut self) {
        let locks = self.syscfg.read(0x1c);
        let active = self.lockup_break
            || self.rcc.clock_failed()
            || locks & 2 != 0 && locks & 0x100 != 0
            || locks & 4 != 0 && self.pvd.output()
            || locks & 8 != 0 && self.programmer.read(24) & (1 << 31) != 0;
        if !active && !self.break_active {
            return;
        }
        self.break_active = active;
        let now = self.now;
        for id in [
            TimId::One,
            TimId::Eight,
            TimId::Fifteen,
            TimId::Sixteen,
            TimId::Seventeen,
        ] {
            self.tim[id.index()].system_break(active, now);
            self.dirty.tim.insert(id);
        }
        self.timer_cache.events.invalidate_all();
        self.route_timers();
    }

    pub(super) fn timer_enabled(&self, id: TimId) -> bool {
        let (en, bit) = id.gate();
        self.rcc.gate(en, bit)
    }
    pub fn tim(&self, id: TimId) -> &Tim {
        &self.tim[id.index()]
    }
    pub(super) fn timer_deadline(&self) -> Option<Tick> {
        self.timer_cache.events.refresh(|i| {
            let id = TimId::ALL[i];
            if !self.timer_cache.enabled.contains(id) {
                return None;
            }
            let t = self.tim(id);
            let route = &self.timer_cache.outputs[id.index()];
            let due = self.timer_requests.next_event(i, t);
            let output = if route.contains(&true) {
                t.output_deadline(route)
            } else {
                None
            };
            earliest(due, output)
        });
        earliest(
            if self.timer_cache.filters.0 == 0 {
                self.timer_cache.events.next()
            } else {
                earliest(
                    self.timer_cache.events.next(),
                    self.dfsdm
                        .triggers()
                        .filter_map(|(i, sel)| filter_source(i, sel).timer())
                        .filter_map(|(i, ch)| self.tim[i].trigger_deadline(ch))
                        .min(),
                )
            },
            earliest(
                self.adc.trigger_deadline(&self.tim),
                self.dac
                    .timers()
                    .filter_map(|i| self.tim[i].trigger_deadline(None))
                    .min(),
            ),
        )
    }
    pub(super) fn drive_signals(&mut self, mask: u32, levels: u32) {
        // A stopped timer sees the level when its clock returns.
        if self.power.stopped() {
            return;
        }
        let driven = self
            .timer_requests
            .drive(&mut self.tim, mask, levels, self.now);
        self.signals_driven(driven);
    }
    fn signals_driven(&mut self, driven: signal::Driven) {
        for id in TimId::ALL {
            let i = id.index();
            if driven.timers & (1 << i) != 0 {
                self.dirty.tim.insert(id);
                self.timer_cache.events.invalidate(1 << i);
                self.deadline.set(None);
                self.adc
                    .timer_edges(i, self.tim[i].capture_edges(driven.captured[i]), self.now);
            }
        }
        if driven.timers != 0 && self.timer_cache.has_outputs {
            self.route_timers();
        }
    }
    pub(super) fn bind_signal_clocks(&mut self) {
        let rcc = &self.rcc;
        self.timer_requests
            .bind_clocks(rcc.hclk_hz(), self.now, |signal| rcc.measured_hz(signal));
        self.deadline.set(None);
    }
    pub(super) fn sync_signal_clocks(&mut self) {
        if self.timer_requests.clock_deadline().is_some() {
            let driven = self.timer_requests.sync_clocks(&mut self.tim, self.now);
            self.signals_driven(driven);
        }
    }
    pub(super) fn route_watchdogs(&mut self) {
        let all = signal::watchdog(1, 1) * 0x1ff;
        self.drive_signals(all, self.adc.watchdog_outputs() * signal::watchdog(1, 1));
    }
    pub(super) fn invalidate_linked_timers(&mut self) {
        self.timer_cache.events.invalidate_all();
        for id in TimId::ALL {
            self.dirty.tim.insert(id);
        }
    }
    pub(super) fn sync_timers(&mut self) {
        for id in self.timer_cache.enabled {
            let i = id.index();
            let t = &mut self.tim[i];
            let changed = if self.timer_cache.filters.contains(id)
                || self.adc.watches(i)
                || self.dac.timers().any(|j| j == i)
            {
                let (changed, e) = self.timer_requests.sync_edges(i, t, self.now);
                if self.timer_cache.filters.contains(id) {
                    self.dfsdm.edges(|f, sel| filter_source(f, sel).edges(i, e));
                }
                self.adc.timer_edges(i, e, self.now);
                if e.trgo() & 1 != 0 {
                    self.dirty.tim.insert(crate::tim::TimId::Six);
                }
                if e.trgo() & 1 != 0
                    && let Err(reason) = self.dac.signal(
                        mimop_stm32_common::ip::dac::Trigger::Timer(i),
                        self.now,
                        self.rcc.hclk_hz() / self.rcc.pclk1_hz().max(1),
                    )
                {
                    self.attention.set_unsupported(reason.into());
                }
                changed
            } else {
                self.timer_requests.sync(i, t, self.now)
            };
            if changed
                || self
                    .timer_cache
                    .events
                    .at(i)
                    .is_some_and(|due| due <= self.now)
            {
                self.timer_cache.events.invalidate(1 << i);
            }
            if changed && t.peek(DIER) & 0xff != 0 {
                self.dirty.tim.insert(id);
            }
        }
        if self.timer_requests.propagate(&mut self.tim, self.now) {
            self.invalidate_linked_timers();
        }
    }
    pub(super) fn rebuild_timer_cache(&mut self) {
        self.refresh_filter_sources();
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
                if self.tim(id).uses_input(ch) || self.tim(id).linked_input(ch).is_some() {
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
        self.timer_cache.events.invalidate_all();
        self.timer_cache.pads.clear();
        self.timer_cache.has_outputs = false;
        self.timer_cache.outputs.fill([false; 4]);
        for &(p, pin, af, id, ch) in TIMERS {
            if self.alternate(p, pin, af) {
                self.timer_cache.pads.push((p, pin, id, ch));
                if self.timer_cache.enabled.contains(id) {
                    self.timer_cache.has_outputs = true;
                    self.timer_cache.outputs[id.index()][ch % 4] = true;
                }
            }
        }
    }
    pub(super) fn refresh_timers(&mut self) {
        self.timer_cache.events.invalidate_all();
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
        self.timer_cache.events.invalidate(1 << id.index());
        self.dirty.tim.insert(id);
        let dac = self
            .dac
            .watches(mimop_stm32_common::ip::dac::Trigger::Timer(i));
        let before =
            (self.adc.watches(i) || self.timer_cache.filters.contains(id) || dac).then(|| {
                t.sync(self.now);
                t.trigger_levels()
            });
        if let Some(reason) = self.timer_requests.write(i, t, off, v, lanes, self.now) {
            self.attention
                .set_unsupported(format!("STM32L476 TIM{} {reason}", id.number()));
        }

        if let Some(before) = before {
            let e = t.write_edges(before, off, v & lanes);
            if self.timer_cache.filters.contains(id) {
                self.dfsdm.edges(|f, sel| filter_source(f, sel).edges(i, e));
            }
            self.adc.timer_edges(i, e, self.now);
            if dac && e.trgo() & 1 != 0 {
                self.dirty.tim.insert(TimId::Six);
                self.deadline.set(None);
                if let Err(reason) = self.dac.signal(
                    mimop_stm32_common::ip::dac::Trigger::Timer(i),
                    self.now,
                    self.rcc.hclk_hz() / self.rcc.pclk1_hz().max(1),
                ) {
                    self.attention.set_unsupported(reason.into());
                }
            }
        }
        if self.timer_requests.propagate(&mut self.tim, self.now) || matches!(off, 8 | 24 | 28 | 32)
        {
            self.timer_cache.events.invalidate_all();
            for id in TimId::ALL {
                self.dirty.tim.insert(id);
            }
        }
        if matches!(off, CR2 | CCMR1 | CCMR2 | CCER | SMCR | OR | 0x60) {
            self.rebuild_timer_inputs();
            self.bind_signal_clocks();
        }
        if matches!(off, 68 | 96 | 100) {
            self.analog_breaks();
        }
        self.update_comp();
        self.route_timers();
    }
    fn timer_aux(&mut self) {
        if !self.timer_requests.auxiliary_inputs() {
            return;
        }
        for (port, pin, af, id, signal) in [
            (PortId::A, 11, 2, TimId::One, 2),
            (PortId::A, 12, 1, TimId::One, 0),
            (PortId::A, 6, 1, TimId::One, 1),
            (PortId::B, 12, 1, TimId::One, 1),
            (PortId::A, 9, 14, TimId::Fifteen, 1),
            (PortId::B, 12, 14, TimId::Fifteen, 1),
            (PortId::B, 5, 14, TimId::Sixteen, 1),
            (PortId::A, 10, 14, TimId::Seventeen, 1),
            (PortId::B, 4, 14, TimId::Seventeen, 1),
            (PortId::A, 0, 14, TimId::Two, 0),
            (PortId::A, 15, 2, TimId::Two, 0),
            (PortId::A, 5, 2, TimId::Two, 0),
            (PortId::D, 2, 2, TimId::Three, 0),
            (PortId::A, 0, 3, TimId::Eight, 0),
            (PortId::A, 6, 3, TimId::Eight, 1),
            (PortId::B, 6, 3, TimId::Eight, 2),
            (PortId::B, 7, 3, TimId::Eight, 1),
            (PortId::C, 9, 1, TimId::Eight, 2),
        ] {
            let index = port.index();
            let i = id.index();
            if self.tim[i].uses_aux(signal) && self.alternate(port, pin, af) {
                let high = self.gpio[index].pad_levels() & (1 << pin) != 0;
                if self
                    .timer_requests
                    .auxiliary(i, &mut self.tim[i], signal, high, self.now)
                {
                    self.timer_cache.events.invalidate(1 << i);
                    self.dirty.tim.insert(id);
                    self.deadline.set(None);
                }
            }
        }
    }
    pub(super) fn route_timers(&mut self) {
        self.timer_aux();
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
            if ch >= 4 {
                continue;
            }
            levels[id.index()][ch] |= self.gpio(p).pad_levels() & (1 << pin) != 0;
        }
        for &(id, ch) in &self.timer_cache.inputs {
            let i = id.index();
            let t = &mut self.tim[i];
            let (from, pad) = t.linked_input(ch).unwrap_or((i, ch));
            let high = levels[from][pad];
            if self.power.stopped() || !self.timer_cache.enabled.contains(id) {
                t.prime_input(ch, high);
                continue;
            }
            let captured = self.timer_requests.capture(i, t, ch, high, self.now);
            self.adc.timer_edges(i, t.capture_edges(captured), self.now);
            self.timer_cache.events.invalidate(1 << id.index());
            self.dirty.tim.insert(id);
        }
        if self.timer_requests.propagate(&mut self.tim, self.now) {
            self.timer_cache.events.invalidate_all();
            for id in TimId::ALL {
                self.dirty.tim.insert(id);
            }
        }
    }
}
