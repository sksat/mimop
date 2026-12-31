use super::*;
use crate::af::timer_pins;

// A bit denotes one physical TI source (4 * timer + TI), even if direct
// and indirect channels both listen to it (RM0008 §15.3.6).
#[derive(Clone, Default)]
pub(super) struct CaptureRoutes {
    drives: Vec<(usize, usize, usize, usize)>,
    ports: [u16; 5],
    pins: [u16; 16],
}

impl Stm32f103Bus {
    pub(super) fn timer_aux(&mut self) {
        if !self.timer_requests.auxiliary_inputs() {
            return;
        }
        use PortId::*;
        let remap = self.afio.read(crate::afio::reg::MAPR) >> 6 & 3;
        let (bp, bn) = match remap {
            1 => (A, 6),
            3 => (E, 15),
            _ => (B, 12),
        };
        let (ep, en) = if remap == 3 { (E, 7) } else { (A, 12) };
        let (tp, tn) = timer_pins(TimId::Two, &self.afio)[0];
        for (port, pin, i, signal) in [(bp, bn, 0, 1), (ep, en, 0, 0), (tp, tn, 1, 0)] {
            if self.tim[i].uses_aux(signal)
                && matches!(
                    self.gpio(port).pin_mode(pin),
                    PinMode::InputFloating | PinMode::InputPull { .. }
                )
            {
                let high = self.gpio(port).pad_levels() & (1 << pin) != 0;
                if self
                    .timer_requests
                    .auxiliary(i, &mut self.tim[i], signal, high, self.now)
                {
                    self.invalidate_timer(i);
                    self.mark_timer_lines(i);
                }
            }
        }
    }
    pub fn tim(&self, id: TimId) -> &Tim {
        &self.tim[id.index()]
    }

    pub fn tim_irq(&self, irq: usize) -> bool {
        match irq {
            24 => self.tim[0].break_irq(),
            25 => self.tim[0].update_irq(),
            26 => self.tim[0].trigger_commutation_irq(),
            27 => self.tim[0].compare_irq(),
            28..=30 => self.tim[irq - 27].irq(),
            _ => false,
        }
    }

    pub(super) fn mark_timer_lines(&mut self, i: usize) {
        self.dirty_lines |= [15, 16, 32, 64][i] << 16;
    }
    pub(super) fn invalidate_timer(&mut self, i: usize) {
        self.mark_timer_lines(i);
        self.tim_events.invalidate(1 << i);
        self.timers_dirty.set(true);
        self.events_dirty.set(true);
    }
    pub(super) fn timer_deadline(&self) -> Option<Tick> {
        self.tim_events.refresh(|i| {
            let timer = &self.tim[i];
            let routes = &self.timer_outputs[i];
            if !timer.counting() && timer.filter_deadline().is_none() {
                return None;
            }
            let output = if routes.contains(&true) {
                timer.output_deadline(&std::array::from_fn(|ch| {
                    routes[ch] || ch < 3 && routes[ch + 4]
                }))
            } else {
                None
            };
            earliest(self.timer_requests.next_event(i, timer), output)
        });
        let auto = self.tim[0]
            .auto_enable_deadline()
            .filter(|_| self.tim[0].peek(tim_reg::CR1) & 2 == 0);
        earliest(
            self.tim_events.next(),
            earliest(auto, self.adc_compare_deadline()),
        )
    }

    pub(super) fn invalidate_timers(&self) {
        self.tim_events.invalidate_all();
        self.timers_dirty.set(true);
        self.events_dirty.set(true);
    }

    pub(super) fn rebuild_timer_routes(&mut self) {
        self.invalidate_timers();
        self.captures = CaptureRoutes::default();
        for id in TimId::ALL {
            let i = id.index();
            let pins = timer_pins(id, &self.afio);
            self.timer_outputs[i] = [false; 7];
            for (ch, (port, pin)) in crate::af::timer_drives(id, &self.afio).enumerate() {
                self.timer_outputs[i][ch] = port.capabilities().pads & (1 << pin) != 0
                    && self.afio.debug_drive(port, pin).is_none()
                    && matches!(self.gpio(port).pin_mode(pin), PinMode::OutputAf { .. });
                if self.timer_outputs[i][ch] {
                    self.captures.drives.push((i, ch, port.index(), pin));
                }
            }
            for (source, (port, pin)) in pins.into_iter().enumerate() {
                if !self.tim[i].uses_input(source) {
                    continue;
                }
                let bit = 4 * i + source;
                self.captures.ports[port.index()] |= 1 << bit;
                // A disconnected TI reads low. GPIO mode changes can themselves
                // produce an edge even if the physical pad stays high.
                if port.capabilities().pads & (1 << pin) != 0
                    && self.afio.debug_drive(port, pin).is_none()
                    && matches!(
                        self.gpio(port).pin_mode(pin),
                        PinMode::InputFloating | PinMode::InputPull { .. }
                    )
                {
                    self.captures.pins[bit] = 1 << pin;
                }
            }
        }
    }

    pub(super) fn capture_inputs(&mut self, port: usize, changed: Option<u16>, prime: bool) {
        let mut routes = self.captures.ports[port];
        while routes != 0 {
            let bit = routes.trailing_zeros() as usize;
            routes &= routes - 1;
            let pin = self.captures.pins[bit];
            if changed.is_some_and(|mask| mask & pin == 0) {
                continue;
            }
            let level = self.levels[port] & pin != 0;
            let i = bit / 4;
            let source = bit % 4;
            if prime {
                self.tim[i].prime_input(source, level);
            } else {
                let pulses =
                    self.timer_requests
                        .capture(i, &mut self.tim[i], source, level, self.now);
                if pulses != 0 || self.tim[i].uses_input(source) {
                    self.invalidate_timer(i);
                    self.events_dirty.set(true);
                    self.mark_timer_lines(i);
                    self.timer_edges(i, self.tim[i].capture_edges(pulses));
                    self.adc_cc_events(i, pulses);
                }
            }
        }
        if self.timer_requests.propagate(&mut self.tim, self.now) {
            self.invalidate_timers();
            self.events_dirty.set(true);
            for i in 0..self.tim.len() {
                self.mark_timer_lines(i);
            }
        }
    }

    pub(super) fn sync_timers(&mut self) {
        for i in 0..self.tim.len() {
            self.sync_timer(i);
        }
    }
    fn sync_timer(&mut self, i: usize) {
        self.invalidate_timer(i);
        if self.watches(i) {
            let (_, e) = self
                .timer_requests
                .sync_edges(i, &mut self.tim[i], self.now);
            self.timer_edges(i, e);
        } else {
            self.timer_requests.sync(i, &mut self.tim[i], self.now);
        }
    }

    pub(super) fn service_timers(&mut self) {
        self.trigger_adc(|src, timers, now| {
            matches!(src, adc::Trigger::Compare(i, ch) if timers[i].compare_deadline(ch) == Some(now))
        });
        let bdtr = self.tim[0].peek(tim_reg::BDTR);
        // The shared whole-period shortcut coalesces updates. Isolate the
        // first AOE wrap so it runs the output-enable side effect as well.
        if self.tim[0].auto_enable_deadline() == Some(self.now) {
            self.tim[0].sync(Tick(self.now.0 - 1));
        }
        for i in 0..self.tim.len() {
            if self.tim[i].counting() || self.tim[i].filter_deadline().is_some() {
                self.sync_timer(i);
            }
        }
        if self.timer_requests.propagate(&mut self.tim, self.now) {
            self.invalidate_timers();
            self.events_dirty.set(true);
            for i in 0..self.tim.len() {
                self.mark_timer_lines(i);
            }
        }
        if self.captures.drives.is_empty() {
            return;
        }
        // AOE can give TIM1 ownership of a pad at update without an MMIO write.
        if bdtr != self.tim[0].peek(tim_reg::BDTR) {
            self.refresh_pads(self.snapshot());
            return;
        }
        let mut ports = 0u8;
        let mut before = [None; 5];
        for &(i, ch, p, pin) in &self.captures.drives {
            if let Some(level) = self.tim[i].output(ch) {
                if ports & (1 << p) == 0 {
                    before[p] = self.pad_snapshot(p);
                    ports |= 1 << p;
                }
                self.gpio[p].set_af_output(pin, Some(level));
            }
        }
        // EXTI observes all simultaneous output changes on a port together.
        while ports != 0 {
            let p = ports.trailing_zeros() as usize;
            ports &= ports - 1;
            self.sample_port(p, before[p], false);
        }
    }
}
