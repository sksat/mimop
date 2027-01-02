use super::*;
use crate::tim::signal;

#[derive(Default, Debug, Clone)]
pub(super) struct Routes {
    pub(super) nss: [Vec<(usize, usize)>; 6],
    pub(super) spi_ports: u16,
    pub(super) spi: [SpiRoute; 6],
    cts_ports: u16,
    cts: Vec<(usize, usize, usize)>,
    data: Vec<(usize, usize, usize, bool)>,
    ck: Vec<(usize, usize, usize)>,
    rts: Vec<(usize, usize, usize)>,
    pins: Vec<(usize, usize, usize, usize)>,
    hr: Vec<(usize, usize, usize)>,
    pub(super) channels: [[bool; 4]; 14],
}

#[derive(Default, Debug, Clone)]
pub(super) struct SpiRoute {
    pub clock: Option<(usize, usize)>,
    pub mck: Option<(usize, usize)>,
    pub mosi: Option<(usize, usize)>,
    pub miso: Option<(usize, usize)>,
}

impl Stm32h743Bus {
    pub fn tim_irq(&self, irq: usize) -> bool {
        use TimId::*;
        let t = |id: TimId| self.rcc.timer_gate(id).0.then_some(&self.tim[id as usize]);
        let active = |id| t(id).is_some_and(Tim::irq);
        match irq {
            24 => t(Tim1).is_some_and(Tim::break_irq),
            25 => t(Tim1).is_some_and(Tim::update_irq),
            26 => t(Tim1).is_some_and(Tim::trigger_commutation_irq),
            27 => t(Tim1).is_some_and(Tim::compare_irq),
            28 => active(Tim2),
            29 => active(Tim3),
            30 => active(Tim4),
            43 => t(Tim8).is_some_and(Tim::break_irq) || active(Tim12),
            44 => t(Tim8).is_some_and(Tim::update_irq) || active(Tim13),
            45 => t(Tim8).is_some_and(Tim::trigger_commutation_irq) || active(Tim14),
            46 => t(Tim8).is_some_and(Tim::compare_irq),
            50 => active(Tim5),
            54 => {
                active(Tim6)
                    || self.rcc.link_enabled(crate::dac::GATE) && self.adc.model.dac().irq()
            }
            55 => active(Tim7),
            116 => active(Tim15),
            117 => active(Tim16),
            118 => active(Tim17),
            _ => false,
        }
    }

    pub(crate) fn rebuild_routes(&mut self) {
        self.rebuild_mux(false);
    }
    pub(crate) fn rebuild_routes_restored(&mut self) {
        self.timer_requests.rebuild_inputs(&self.tim);
        self.rebuild_mux(true);
    }
    fn rebuild_mux(&mut self, restore: bool) {
        self.timer_events.invalidate_all();
        self.deadline.set(None);
        for (port, pin, _, _) in self.routes.pins.drain(..) {
            self.gpio[port].set_af_output(pin, None);
        }
        for (port, pin, _) in self.routes.rts.drain(..).chain(self.routes.ck.drain(..)) {
            self.gpio[port].set_af_output(pin, None);
            self.dirty_ports |= 1 << port;
        }
        for pads in &mut self.routes.nss {
            for (port, pin) in pads.drain(..) {
                self.gpio[port].set_af_output(pin, None);
                self.dirty_ports |= 1 << port;
            }
        }
        self.routes.spi_ports = 0;
        for route in &mut self.routes.spi {
            for (port, pin) in [route.miso, route.mosi, route.clock, route.mck]
                .into_iter()
                .flatten()
            {
                self.gpio[port].set_af_output(pin, None);
                self.dirty_ports |= 1 << port;
            }
            *route = SpiRoute::default();
        }
        // DS12110, PC4/6/7 carry I2S1/2/3 MCK.
        for (i, (pin, af)) in [(4, 5), (6, 5), (7, 6)].into_iter().enumerate() {
            if self.alternate(PortId::C, pin, af) {
                self.routes.spi[i].mck = Some((PortId::C as usize, pin));
            }
        }
        // Resolve AF inputs only when the mux changes.
        for port in PortId::ALL {
            let index = port as usize;
            let modes = self.gpio[index].config(gpio_reg::MODER);
            let mut pins = (modes >> 1) & !modes & 0x5555_5555;
            while pins != 0 {
                let pin = pins.trailing_zeros() as usize / 2;
                pins &= pins - 1;
                use mimop::bus_component::BusSignal::*;
                for (i, route) in self.routes.spi.iter_mut().enumerate() {
                    for (signal, dest) in [
                        (Sck, &mut route.clock),
                        (Mosi, &mut route.mosi),
                        (Miso, &mut route.miso),
                    ] {
                        if let Some(af) = crate::af::bus_af(port, pin, signal, i as u8 + 1)
                            && Self::pad_alternate(&self.gpio[index], pin, af)
                        {
                            *dest = Some((index, pin));
                            self.routes.spi_ports |= 1 << index;
                            self.dirty_ports |= 1 << index;
                        }
                    }
                }
            }
        }
        for &(port, pin, af, id) in crate::spi::NSS_PINS {
            if self.alternate(port, pin, af) {
                self.routes.spi_ports |= 1 << port as usize;
                self.routes.nss[id.index()].push((port as usize, pin));
            }
        }
        for (port, pin, _, _) in self.routes.data.drain(..) {
            self.gpio[port].set_af_output(pin, None);
            self.dirty_ports |= 1 << port;
        }
        for &(port, pin, af, id, tx) in usart::DATA_PINS {
            if self.alternate(port, pin, af) {
                self.routes.data.push((port as usize, pin, id as usize, tx));
            }
        }
        self.routes.channels = [[false; 4]; 14];
        for &(port, pin, af, id, ch) in tim::PINS {
            if self.alternate(port, pin, af) {
                self.routes.pins.push((port as usize, pin, id as usize, ch));
                self.routes.channels[id as usize][ch % 4] = true;
            }
        }
        for (port, pin, _) in self.routes.hr.drain(..) {
            self.gpio[port].set_af_output(pin, None);
            self.dirty_ports |= 1 << port;
        }
        for line in 0..10 {
            let (port, pin, af) = match line {
                0..=2 => (PortId::C, 6 + line, 1),
                3..=7 => (PortId::A, 5 + line, 2),
                _ => (PortId::G, line - 2, 2),
            };
            if self.alternate(port, pin, af) {
                self.routes.hr.push((port as usize, pin, line));
            }
        }
        self.routes.cts.clear();
        self.routes.cts_ports = 0;
        for &(port, pin, af, id) in usart::CTS_PINS {
            if self.alternate(port, pin, af) {
                self.routes.cts_ports |= 1 << port as usize;
                self.routes.cts.push((port as usize, pin, id as usize));
            }
        }
        for &(port, pin, af, id) in usart::RTS_PINS {
            if self.alternate(port, pin, af) {
                self.routes.rts.push((port as usize, pin, id as usize));
            }
        }
        use UsartId::*;
        for (port, pin, id) in [
            (PortId::A, 8, Usart1),
            (PortId::A, 4, Usart2),
            (PortId::D, 7, Usart2),
            (PortId::B, 12, Usart3),
            (PortId::C, 12, Usart3),
            (PortId::D, 10, Usart3),
            (PortId::C, 8, Usart6),
            (PortId::G, 7, Usart6),
        ] {
            if self.alternate(port, pin, 7) {
                self.routes.ck.push((port as usize, pin, id as usize));
            }
        }
        self.refresh_pads();
        // Removing the last route must release CTS even with no dirty pads.
        self.sample_cts(restore);
    }

    pub(super) fn refresh_pads(&mut self) {
        for id in SpiId::ALL {
            self.drive_nss(id.index());
        }
        self.drive_timers();
        self.prime_inputs();
        self.drive_rts();
    }

    pub(crate) fn serial_output(&self, port: PortId, pin: usize) -> Option<bool> {
        if port == PortId::C && pin == 5 && Self::pad_alternate(self.gpio(port), pin, 13) {
            return (self.read_comp(12) & 1 != 0).then_some(self.read_comp(0) & 1 != 0);
        }
        let p = port as usize;
        for &(q, n, i, tx) in &self.routes.data {
            let u = &self.usart[i];
            if (p, pin) == (q, n) && tx != u.swapped() {
                if u.config(usart::reg::CR2).unwrap_or_default() & usart::bit::CR2_SLVEN != 0 {
                    let nss = self
                        .routes
                        .cts
                        .iter()
                        .any(|&(p, n, j)| i == j && self.gpio[p].pad_levels() & (1 << n) != 0);
                    return u.slave_pad(nss);
                }
                return u.tx_pad_at(self.now);
            }
        }
        for &(q, n, i) in &self.routes.ck {
            if (p, pin) == (q, n) {
                return self.usart[i].clock_level();
            }
        }
        self.routes
            .rts
            .iter()
            .find(|&&(q, n, _)| (p, pin) == (q, n))
            .and_then(|&(_, _, i)| self.usart[i].rts_high())
    }

    /// The VCP retains its fixed direction. External peers may also drive a shared TX pad.
    pub(super) fn slave_input(&mut self, port: usize, pin: usize) {
        let Some(&(_, _, i)) = self
            .routes
            .ck
            .iter()
            .chain(&self.routes.cts)
            .find(|&&(p, n, _)| p == port && n == pin)
        else {
            return;
        };
        let u = &self.usart[i];
        let cr2 = u.config(usart::reg::CR2).unwrap_or_default();
        if cr2 & usart::bit::CR2_SLVEN == 0 {
            return;
        }
        let level = |p: usize, n: usize| self.gpio[p].pad_levels() & (1 << n) != 0;
        let nss = cr2 & usart::bit::CR2_DIS_NSS == 0
            && self
                .routes
                .cts
                .iter()
                .any(|&(p, n, j)| i == j && level(p, n));
        if !nss && !self.routes.ck.contains(&(port, pin, i)) {
            return;
        }
        let rx = self
            .routes
            .data
            .iter()
            .any(|&(p, n, j, tx)| i == j && tx == u.swapped() && level(p, n));
        let ck = level(port, pin);
        let now = self.now;
        self.usart_mut(UsartId::ALL[i]).slave_edge(now, nss, ck, rx);
    }
    pub(super) fn routed_rx(&self, port: PortId, pin: usize) -> Option<UsartId> {
        self.routes.data.iter().find_map(|&(p, n, i, tx)| {
            let u = &self.usart[i];
            (p == port as usize && n == pin && tx == (u.swapped() ^ u.single_wire()))
                .then_some(UsartId::ALL[i])
        })
    }
    pub fn push_rx_on_pin(&mut self, port: PortId, pin: usize, word: u16, at: Tick) -> bool {
        let Some(id) = self.routed_rx(port, pin) else {
            return false;
        };
        self.usart_mut(id).push_rx(word, at)
    }
    pub(crate) fn drive_rts(&mut self) {
        for &(port, pin, id, tx) in &self.routes.data {
            let u = &self.usart[id];
            if let Some(level) = u.tx_level().filter(|_| tx != u.swapped()) {
                self.gpio[port].set_af_output(pin, Some(level));
                self.dirty_ports |= 1 << port;
            } else {
                self.gpio[port].set_af_output(pin, None);
            }
        }

        for &(port, pin, id) in &self.routes.ck {
            self.gpio[port].set_af_output(pin, self.usart[id].clock_level());
            self.dirty_ports |= 1 << port;
        }
        for &(port, pin, id) in &self.routes.rts {
            self.gpio[port].set_af_output(pin, self.usart[id].rts_high());
            self.dirty_ports |= 1 << port;
        }
    }

    fn sample_cts(&mut self, restore: bool) {
        // Assume an unrouted CTS is low.
        let mut high = [false; 9];
        for &(port, pin, id) in &self.routes.cts {
            high[id] |= self.gpio[port].pad_levels() & (1 << pin) != 0;
        }
        for (i, (u, level)) in self.usart.iter_mut().zip(high).enumerate() {
            if restore {
                u.bind_cts(level);
            } else if u.sample_cts(level, self.now) {
                self.deadline.set(None);
                self.usart_lines_dirty |= 1 << i;
                self.usart_events.invalidate(1 << i);
            }
        }
    }

    // Switching the AF mux or CCxS must not turn a held level into a capture.
    fn prime_inputs(&mut self) {
        for &(port, pin, i, ch) in &self.routes.pins {
            let high = self.gpio[port].pad_levels() & (1 << pin) != 0;
            if self.tim[i].uses_input(ch) {
                self.tim[i].prime_input(ch, high);
            }
            if let Some(linked) = self.linked_timer(i, ch) {
                self.tim[linked].prime_input(ch, high);
            }
        }
    }

    pub(crate) fn core_lockup(&mut self) {
        if self.break_locks & 64 != 0 {
            self.lockup_break = true;
            self.update_breaks();
        }
    }
    /// RM0433 §12.3.6 (SYSCFG_CFGR) connects the lockable sources. A failed HSE always breaks.
    pub(super) fn update_breaks(&mut self) {
        let active = self.lockup_break
            || self.rcc.clock_failed()
            || self.break_locks & 4 != 0 && self.pvd.output()
            || self.memory_fault();
        if !active && !self.break_active {
            return;
        }
        self.break_active = active;
        let now = self.now;
        for id in [
            TimId::Tim1,
            TimId::Tim8,
            TimId::Tim15,
            TimId::Tim16,
            TimId::Tim17,
        ] {
            self.tim[id as usize].system_break(active, now);
        }
        if self.rcc.link_enabled(crate::hrtim::GATE) {
            let clock = self.hrtim_clock();
            let h = self.hrtim.get_or_insert_with(Default::default);
            h.configure(now, clock);
            h.system_fault(active);
        }
        self.invalidate_linked_timers();
        self.drive_timers();
    }
    pub(super) fn drive_hrtim(&mut self) {
        for &(port, pin, line) in &self.routes.hr {
            self.gpio[port].set_af_output(pin, self.hrtim.as_ref().and_then(|h| h.drive(line)));
            self.dirty_ports |= 1 << port;
        }
    }
    fn drive_timers(&mut self) {
        if !self.routes.hr.is_empty() {
            self.drive_hrtim();
        }
        for &(port, pin, i, ch) in &self.routes.pins {
            self.gpio[port].set_af_output(pin, self.tim[i].output(ch));
            self.dirty_ports |= 1 << port;
        }
    }
    pub(super) fn output_due(&self) -> Option<Tick> {
        if self.routes.pins.is_empty() {
            return None;
        }
        self.tim
            .iter()
            .zip(&self.routes.channels)
            .filter(|(t, mask)| t.counting() && mask.contains(&true))
            .filter_map(|(t, mask)| t.output_deadline(mask).or_else(|| t.auto_enable_deadline()))
            .min()
    }
    pub(super) fn invalidate_linked_timers(&mut self) {
        self.timer_events.invalidate_all();
        self.lines_dirty = true;
        self.deadline.set(None);
        for id in TimId::ALL {
            self.timer_lines_dirty |= id.irq_mask();
        }
    }
    /// Deliver changes of the on-chip signals to the inputs that selected them.
    pub(super) fn route_signals(&mut self) {
        if self.timer_requests.observed() != 0 || self.lptim.uses_audio() {
            self.refresh_signals();
        }
    }
    fn refresh_signals(&mut self) {
        // A stopped timer sees the level when its clock returns.
        if self.power.deep() {
            return;
        }
        let audio = self.links.audio.as_ref();
        let frames = audio.map_or(0, |a| a.sai.frame_syncs());
        let wakeup = self.rtc.registers.interrupts()[2];
        let spdif = self.spdif().is_some_and(|rx| rx.frame_sync());
        let levels = self.adc.comp.value & (signal::COMP1 | signal::COMP2)
            | (self.adc.model.watchdog_outputs() * signal::watchdog(1, 1))
            | ((u32::from(frames) * signal::SAI1_FS_A) & signal::SAI_FS)
            | (u32::from(wakeup) * signal::RTC_WAKEUP)
            | (u32::from(spdif) * signal::SPDIF_FRAME);
        let driven = self
            .timer_requests
            .drive(&mut self.tim, !signal::CLOCKS, levels, self.now);
        self.signals_driven(driven);
        if self.lptim.uses_audio() {
            self.lptim.audio(frames, self.now);
            self.deadline.set(None);
            self.lines_dirty = true;
        }
    }
    fn signals_driven(&mut self, driven: signal::Driven) {
        if driven.timers == 0 {
            return;
        }
        for i in mimop_stm32_common::boundary::indices(driven.timers.into()) {
            self.timer_events.invalidate(1 << i);
            self.timer_lines_dirty |= TimId::ALL[i].irq_mask();
            if driven.captured[i] != 0 && self.adc.watched & (1 << i) != 0 {
                let edges = self.tim[i].capture_edges(driven.captured[i]);
                self.adc.model.timer_edges(i, edges, self.now);
                self.update_adc_deadlines(self.now);
            }
        }
        self.lines_dirty = true;
        self.deadline.set(None);
        self.drive_timers();
    }
    pub(super) fn bind_signal_clocks(&mut self) {
        let rcc = &self.rcc;
        self.timer_requests
            .bind_clocks(rcc.clocks().cpu_hz, self.now, |signal| {
                rcc.measured_hz(signal)
            });
        self.deadline.set(None);
    }
    pub(super) fn sync_signals(&mut self) {
        if self.timer_requests.clock_deadline().is_some() {
            let driven = self.timer_requests.sync_clocks(&mut self.tim, self.now);
            self.signals_driven(driven);
        }
        self.route_signals();
    }
    /// Whether an SAI frame edge has a listener.
    pub(super) fn audio_observed(&self) -> bool {
        self.timer_requests.observed() & signal::SAI_FS != 0 || self.lptim.uses_audio()
    }
    /// The timer that captures the pad of another timer's channel (TIM15_TISEL).
    fn linked_timer(&self, i: usize, ch: usize) -> Option<usize> {
        let linked = TimId::Tim15 as usize;
        (ch < 2 && self.tim[linked].linked_input(ch) == Some((i, ch))).then_some(linked)
    }
    pub(super) fn sync_timers(&mut self, now: Tick) {
        let mut dac = 0u16;
        let mut can = [0u8; 14];
        for (i, t) in self.tim.iter_mut().enumerate() {
            let changed = if self.adc.watched & (1 << i) != 0 {
                let (changed, edges) = self.timer_requests.sync_edges(i, t, now);
                if i == TimId::Tim12 as usize {
                    for edge in [1, 2] {
                        if edges.trgo() & edge != 0 {
                            self.mux.edge(Some(7), Some(7), edge == 1);
                        }
                    }
                }
                self.adc.model.timer_edges(i, edges, now);
                if edges.trgo() & 1 != 0 {
                    dac |= self.adc.dac_mask & (1 << i);
                }
                can[i] = (edges.trgo() & 3) as u8;
                changed
            } else {
                self.timer_requests.sync(i, t, now)
            };
            if changed {
                self.lines_dirty = true;
                self.timer_lines_dirty |= TimId::ALL[i].irq_mask();
            }
            if changed || self.timer_events.at(i).is_some_and(|due| due <= now) {
                self.timer_events.invalidate(1 << i);
            }
        }
        while dac != 0 {
            self.dac_edge(crate::dac::Trigger::Tim(dac.trailing_zeros() as usize), now);
            dac &= dac - 1;
        }
        for i in mimop_stm32_common::boundary::indices(self.can.watched.into()) {
            self.fdcan_timer(i, can[i]);
        }
        if self.timer_requests.propagate(&mut self.tim, now) {
            self.invalidate_linked_timers();
        }
        if self.adc.watched != 0 {
            self.adc_changed();
        }
        self.drive_timers();
        self.sample_ports();
    }
    pub(super) fn sample_hrtim_inputs(&mut self) {
        if self
            .hrtim
            .as_ref()
            .is_none_or(|h| h.flt == [0; 2] && !h.events_used())
            || !self.rcc.link_enabled(crate::hrtim::GATE)
        {
            return;
        }
        use PortId::*;
        let pins = [(A, 15), (C, 11), (D, 4), (B, 3), (G, 10)].map(|(port, pin)| {
            self.alternate(port, pin, 2)
                .then(|| self.gpio(port).pad_levels() & (1 << pin) != 0)
        });
        self.hrtim.as_mut().unwrap().fault_inputs(self.now, pins);
        if self.hrtim.as_ref().unwrap().events_used() {
            let pads = [
                (C, 10, 2),
                (C, 12, 2),
                (D, 5, 2),
                (G, 11, 2),
                (G, 12, 2),
                (B, 4, 3),
                (B, 5, 3),
                (B, 6, 3),
                (B, 7, 3),
                (G, 13, 2),
            ]
            .map(|(port, pin, af)| {
                self.alternate(port, pin, af)
                    .then(|| self.gpio(port).pad_levels() & (1 << pin) != 0)
            });
            let h = self.hrtim.as_mut().unwrap();
            h.event_inputs(pads);
            let pulses = std::mem::take(&mut h.pulses);
            if pulses != 0 {
                self.adc.model.hrtim_edges(pulses, self.now);
                self.update_adc_deadlines(self.now);
            }
        }
        self.deadline.set(None);
        self.lines_dirty = true;
        self.drive_hrtim();
    }
    /// Pulses on the internal signals that `source` selects, one for each external event.
    pub(super) fn hrtim_events(&mut self, source: u32, pulses: [bool; 10]) {
        if !self.rcc.link_enabled(crate::hrtim::GATE) {
            return;
        }
        let now = self.now;
        let Some(h) = self.hrtim.as_mut().filter(|h| h.events_used()) else {
            return;
        };
        h.sync(now);
        h.internal_events(source, pulses);
        let pulses = std::mem::take(&mut h.pulses);
        if pulses != 0 {
            self.adc.model.hrtim_edges(pulses, now);
            self.update_adc_deadlines(now);
        }
        self.deadline.set(None);
        self.lines_dirty = true;
        self.drive_hrtim();
    }
    pub(super) fn timer_aux(&mut self) {
        self.sample_hrtim_inputs();
        if !self.timer_requests.auxiliary_inputs() {
            return;
        }
        for (port, pin, af, id, signal) in [
            (PortId::A, 12, 1, TimId::Tim1, 0),
            (PortId::A, 6, 1, TimId::Tim1, 1),
            (PortId::B, 12, 1, TimId::Tim1, 1),
            (PortId::E, 15, 1, TimId::Tim1, 1),
            (PortId::E, 6, 1, TimId::Tim1, 2),
            (PortId::E, 7, 1, TimId::Tim1, 0),
            (PortId::G, 4, 1, TimId::Tim1, 2),
            (PortId::G, 5, 1, TimId::Tim1, 0),
            (PortId::A, 0, 4, TimId::Tim15, 1),
            (PortId::E, 3, 4, TimId::Tim15, 1),
            (PortId::B, 4, 1, TimId::Tim16, 1),
            (PortId::F, 10, 1, TimId::Tim16, 1),
            (PortId::B, 5, 1, TimId::Tim17, 1),
            (PortId::G, 6, 1, TimId::Tim17, 1),
            (PortId::A, 0, 1, TimId::Tim2, 0),
            (PortId::A, 15, 1, TimId::Tim2, 0),
            (PortId::A, 5, 1, TimId::Tim2, 0),
            (PortId::D, 2, 2, TimId::Tim3, 0),
            (PortId::E, 0, 2, TimId::Tim4, 0),
            (PortId::A, 4, 2, TimId::Tim5, 0),
            (PortId::A, 0, 3, TimId::Tim8, 0),
            (PortId::A, 6, 3, TimId::Tim8, 1),
            (PortId::A, 8, 3, TimId::Tim8, 2),
            (PortId::G, 2, 3, TimId::Tim8, 1),
            (PortId::G, 3, 3, TimId::Tim8, 2),
            (PortId::G, 8, 3, TimId::Tim8, 0),
        ] {
            let index = port as usize;
            let i = id as usize;
            if self.tim[i].uses_aux(signal) && self.alternate(port, pin, af) {
                let high = self.gpio[index].pad_levels() & (1 << pin) != 0;
                if self
                    .timer_requests
                    .auxiliary(i, &mut self.tim[i], signal, high, self.now)
                {
                    self.timer_lines_dirty |= id.irq_mask();
                    self.timer_events.invalidate(1 << i);
                    self.deadline.set(None);
                }
            }
        }
    }
    pub(super) fn sample_ports(&mut self) {
        if self.dirty_ports != 0 {
            self.timer_aux();
            self.sample_dirty_ports();
        }
    }

    fn sample_dirty_ports(&mut self) {
        let mut dirty = std::mem::take(&mut self.dirty_ports);
        if dirty & 0x104 != 0 && self.rtc_pins() {
            self.sample_rtc();
        }
        if dirty & self.routes.spi_ports != 0 {
            self.sample_spi_inputs(&mut dirty);
        }
        if dirty & self.routes.cts_ports != 0 {
            self.sample_cts(false);
        }
        self.pwr.sample_wakeup(&self.gpio, false);
        self.lines_dirty = true;
        self.exti_lines_dirty = true;
        while dirty != 0 {
            let port = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            // External devices still see CS even when the MCU is powered down.
            self.refresh_cs(port);
            if self.power == PowerState::Standby {
                continue;
            }
            let levels = self.gpio[port].pad_levels();
            let changed = self.exti.sample(port, levels, &self.exticr);
            if changed & levels & 512 != 0
                && self.exticr[2] >> 4 & 15 == port as u32
                && self.rcc.link_enabled(crate::dac::GATE)
            {
                self.dac_edge(crate::dac::Trigger::Exti9, self.now);
                self.adc_changed();
            }
            for line in [0, 2] {
                if changed & (1 << line) != 0 && (self.exticr[0] >> (line * 4)) & 15 == port as u32
                {
                    let high = levels & (1 << line) != 0;
                    if line == 0 && self.rcc.dma_clocks() != 0 {
                        self.mux.edge(Some(6), Some(6), high);
                    }
                    if self.rcc.bdma_enabled() {
                        let n = (line / 2) as u8;
                        self.mux2.edge(Some(14 + n), Some(20 + n), high);
                    }
                }
            }
            if self.adc.pads {
                for line in [11, 15] {
                    let bit = 1 << line;
                    if changed & bit != 0
                        && (self.exticr[line / 4] >> (4 * (line % 4))) & 15 == port as u32
                    {
                        self.adc.model.exti_edge(
                            line as u32,
                            if levels & bit != 0 { 1 } else { 2 },
                            self.now,
                        );
                        self.adc_changed();
                    }
                }
            }
            if self.power.deep() {
                continue;
            }
            for &(p, pin, i, ch) in &self.routes.pins {
                if p != port || ch >= 4 {
                    continue;
                }
                let own = self.tim[i].uses_input(ch).then_some(i);
                for i in own.into_iter().chain(self.linked_timer(i, ch)) {
                    self.timer_lines_dirty |= TimId::ALL[i].irq_mask();
                    self.timer_events.invalidate(1 << i);
                    let captured = self.timer_requests.capture(
                        i,
                        &mut self.tim[i],
                        ch,
                        levels & (1 << pin) != 0,
                        self.now,
                    );
                    if captured != 0 {
                        if self.adc.watched & (1 << i) != 0 {
                            self.adc.model.timer_edges(
                                i,
                                self.tim[i].capture_edges(captured),
                                self.now,
                            );
                        }
                        self.deadline.set(None);
                    }
                }
            }
        }
        if self.adc.watched != 0 {
            self.adc_changed()
        }
        if self.timer_requests.propagate(&mut self.tim, self.now) {
            self.timer_events.invalidate_all();
            self.lines_dirty = true;
            self.deadline.set(None);
            for id in TimId::ALL {
                self.timer_lines_dirty |= id.irq_mask();
            }
        }
    }
    pub(crate) fn take_line_change(&mut self) -> bool {
        self.sample_ports();
        std::mem::take(&mut self.lines_dirty)
    }
    pub(crate) fn take_exti_event(&mut self) -> bool {
        self.exti.take_event()
    }
    pub(super) fn write_timer(
        &mut self,
        id: TimId,
        offset: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        self.deadline.set(None);
        self.lines_dirty = true;
        let i = id as usize;
        self.timer_events.invalidate(1 << i);
        self.timer_lines_dirty |= id.irq_mask();
        if matches!(
            offset,
            tim::reg::CR2
                | tim::reg::SMCR
                | tim::reg::CCMR1
                | tim::reg::CCMR2
                | tim::reg::CCER
                | 0x60
                | 0x68
        ) {
            // A newly selected input starts from the present level.
            self.refresh_signals();
        }
        let before = (self.adc.watched & (1 << i) != 0).then(|| {
            let t = &mut self.tim[i];
            t.sync(self.now);
            t.trigger_levels()
        });
        if let Some(reason) =
            self.timer_requests
                .write(i, &mut self.tim[i], offset, value, lanes, self.now)
        {
            return Err(reason.trim_start_matches("unsupported: "));
        }

        if self.timer_requests.propagate(&mut self.tim, self.now)
            || matches!(offset, 8 | 24 | 28 | 32)
        {
            self.timer_events.invalidate_all();
            self.lines_dirty = true;
            self.deadline.set(None);
            for id in TimId::ALL {
                self.timer_lines_dirty |= id.irq_mask();
            }
        }
        if matches!(offset, 68 | 96 | 100) {
            self.analog_breaks();
        }
        if matches!(offset, 8 | 24 | 28 | 68 | 0x60 | 0x64) {
            self.timer_aux();
        }
        if let Some(before) = before {
            let e = self.tim[i].write_edges(before, offset, value & lanes);
            if i == TimId::Tim12 as usize {
                for edge in [1, 2] {
                    if e.trgo() & edge != 0 {
                        self.mux.edge(Some(7), Some(7), edge == 1);
                    }
                }
            }
            self.adc.model.timer_edges(i, e, self.now);
            if self.adc.dac_mask & (1 << i) != 0 && e.trgo() & 1 != 0 {
                self.dac_edge(crate::dac::Trigger::Tim(i), self.now);
            }
            self.fdcan_timer(i, (e.trgo() & 3) as u8);
            self.adc_changed();
        }
        self.drive_timers();
        if matches!(
            offset,
            tim::reg::CR2
                | tim::reg::SMCR
                | tim::reg::CCER
                | tim::reg::CCMR1
                | tim::reg::CCMR2
                | 0x60
                | 0x68
        ) {
            self.prime_inputs();
            self.bind_signal_clocks();
        }
        self.sample_ports();
        Ok(())
    }
}

#[test]
fn only_routed_ports_need_cts_sampling() {
    let mut bus = Stm32h743Bus::new(None, false);
    assert_eq!(bus.routes.cts_ports, 0);
    {
        let mut d = bus.gpio_mut(PortId::D);
        d.write(gpio_reg::AFRH, 7 << 12, !0);
        d.write(gpio_reg::MODER, 2 << 22, !0);
    }
    assert_eq!(bus.routes.cts_ports, 1 << PortId::D as usize);
    bus.gpio_mut(PortId::D).write(gpio_reg::MODER, 0, !0);
    assert_eq!(bus.routes.cts_ports, 0);
}
