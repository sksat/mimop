use super::*;
use crate::af::timer_pins;

impl Stm32f103Bus {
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

    pub(crate) fn timer_lines(&mut self) -> Option<[bool; 7]> {
        if !self.sample_tim {
            return None;
        }
        let lines = std::array::from_fn(|i| self.tim_irq(24 + i));
        // Held levels may re-pend after exception return (DDI 0403E B1.5.8).
        self.sample_tim = lines.contains(&true);
        Some(lines)
    }

    pub(super) fn timer_deadline(&self) -> Option<Tick> {
        self.tim
            .iter()
            .zip(&self.timer_outputs)
            .flat_map(|(timer, routes)| {
                let output = if routes.contains(&true) {
                    timer.output_deadline(routes)
                } else {
                    None
                };
                [timer.next_event(), output].into_iter().flatten()
            })
            .chain(
                self.tim[0]
                    .auto_enable_deadline()
                    .filter(|_| self.tim[0].peek(tim_reg::CR1) & 2 == 0),
            )
            .chain(self.adc_compare_deadline())
            .min()
    }

    pub(super) fn rebuild_timer_routes(&mut self) {
        self.events_dirty.set(true);
        self.timer_outputs = TimId::ALL.map(|id| {
            timer_pins(id, &self.afio).map(|(port, pin)| {
                port.capabilities().pads & (1 << pin) != 0
                    && self.afio.debug_drive(port, pin).is_none()
                    && matches!(self.gpio(port).pin_mode(pin), PinMode::OutputAf { .. })
            })
        });
    }

    // Reconfiguration seeds the detector without manufacturing an edge.
    pub(super) fn capture_inputs(&mut self, prime: bool) {
        for id in TimId::ALL {
            for (ch, (port, pin)) in timer_pins(id, &self.afio).into_iter().enumerate() {
                let level = port.capabilities().pads & (1 << pin) != 0
                    && self.afio.debug_drive(port, pin).is_none()
                    && matches!(
                        self.gpio(port).pin_mode(pin),
                        PinMode::InputFloating | PinMode::InputPull { .. }
                    )
                    && self.gpio(port).pad_levels() & (1 << pin) != 0;
                let timer = &mut self.tim[id.index()];
                if prime {
                    timer.prime_input(ch, level);
                } else {
                    let pulses = timer.capture_events(ch, level, self.now);
                    if pulses != 0 {
                        self.events_dirty.set(true);
                        self.adc_cc_events(id.index(), pulses);
                    }
                }
            }
        }
    }

    pub(super) fn sync_timers(&mut self) {
        self.sample_tim = true;
        for timer in &mut self.tim {
            timer.sync(self.now);
        }
        self.events_dirty.set(true);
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
        self.sync_timers();
        if !self.timer_outputs.iter().any(|r| r.contains(&true)) {
            return;
        }
        let before = self.snapshot();
        // AOE can give TIM1 ownership of a pad at update without an MMIO write.
        if bdtr != self.tim[0].peek(tim_reg::BDTR) {
            self.refresh_pads(before);
            return;
        }
        self.drive_timers();
        for (i, pad) in before.into_iter().enumerate() {
            self.record_pad_edges(i, pad, self.now);
        }
        self.sample_exti();
    }

    fn drive_timers(&mut self) {
        for id in TimId::ALL {
            let i = id.index();
            if !self.timer_outputs[i].contains(&true) {
                continue;
            }
            for (ch, (port, pin)) in timer_pins(id, &self.afio).into_iter().enumerate() {
                if self.timer_outputs[i][ch]
                    && let Some(level) = self.tim[i].output(ch)
                {
                    self.gpio[port.index()].set_af_output(pin, Some(level));
                }
            }
        }
    }
}
