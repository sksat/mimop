use super::*;
use crate::adc::Trigger;

pub(super) const GATES: [PeripheralId; 2] = [PeripheralId::Adc1, PeripheralId::Adc2];

impl Stm32f103Bus {
    pub(crate) fn adc_registers(&self) -> [[u32; 20]; 2] {
        self.adc
            .each_ref()
            .map(|a| std::array::from_fn(|i| a.peek(i as u32 * 4)))
    }

    /// Host voltages persist across peripheral resets. PC0–5 are unbonded on C8.
    pub fn set_analog_input(&mut self, channel: u8, millivolts: Option<u32>) {
        if matches!(channel, 250 | 251) {
            self.internal.set(channel, millivolts);
            return;
        }
        if let Some(input) = self.analog.get_mut(channel as usize) {
            *input = millivolts.map(|mv| mv.min(3300));
        }
    }

    pub(super) fn refresh_adc(&mut self) {
        self.dirty_lines |= ADC;
        let clocks = self.rcc.clocks();
        let pre = 2 + 2 * ((self.rcc.read(rcc::reg::CFGR) >> 14) & 3);
        for (i, gate) in GATES.into_iter().enumerate() {
            if self.rcc.in_reset(gate) {
                self.adc[i] = Adc::new(i == 1);
            }
            let enabled = self.clocked(gate);
            if let Err(reason) = self.adc[i].clock(
                self.now,
                enabled,
                u64::from(pre * clocks.apb2_div),
                clocks.pclk2_hz > 14_000_000 * pre,
            ) {
                self.attention.set_unsupported(reason.into());
            }
        }
    }

    pub(super) fn write_adc(&mut self, i: usize, o: u32, value: u32, lanes: u32) {
        // A newly selected compare must never replay a match from a lazy TIM's past.
        if o == adc::reg::CR2 {
            self.sync_timers();
        }
        self.events_dirty.set(true);
        self.dirty_lines |= ADC;
        let mapr = self.afio.read(crate::afio::reg::MAPR);
        let mut starts = [false; 2];
        if let Err(reason) = self.adc[i].write(o, value, lanes, self.now, mapr, &mut starts) {
            self.attention.set_unsupported(reason.into());
            return;
        }
        for (injected, start) in [false, true].into_iter().zip(starts) {
            if start {
                self.start_adc(i, injected);
            }
        }
    }
    fn start_adc(&mut self, i: usize, injected: bool) {
        if let Err(reason) = Adc::pair_start(&mut self.adc, i, injected, self.now) {
            self.attention.set_unsupported(reason.into());
        }
    }

    pub(super) fn service_adc(&mut self) -> bool {
        let mut dma = false;
        for adc in &mut self.adc {
            if adc.next_event() != Some(self.now) {
                continue;
            }
            self.dirty_lines |= ADC;
            if let Err(reason) = adc.advance(self.now, |ch| {
                if ch == 16 {
                    return self.internal.temperature.unwrap_or(1410);
                }
                if ch == 17 {
                    return self.internal.reference.unwrap_or(1200);
                }
                let Some((port, pin)) = crate::af::adc_pin(ch) else {
                    return 0;
                };
                if self.gpio[port.index()].pin_mode(pin) == PinMode::Analog {
                    self.analog[ch as usize].unwrap_or(0)
                } else {
                    0
                }
            }) {
                self.attention.set_unsupported(reason.into());
            }
            dma |= adc.dma_request();
        }
        Adc::pack(&mut self.adc);
        dma
    }

    pub(super) fn watches(&self, i: usize) -> bool {
        self.adc.iter().any(|adc| {
            adc.armed()
                && [false, true].into_iter().any(|injected| {
                    matches!(adc.trigger(injected), Some(Trigger::Timer(src))
                if src.timer().is_some_and(|(t, _)| t == i))
                })
        })
    }
    pub(super) fn timer_edges(&mut self, i: usize, e: mimop_stm32_common::ip::tim::trgo::Edges) {
        self.trigger_adc(|src, _, _| matches!(src, Trigger::Timer(s) if s.edges(i, e) & 1 != 0));
    }
    pub(super) fn adc_compare_deadline(&self) -> Option<Tick> {
        let mut next = None;
        for adc in &self.adc {
            if !adc.armed() {
                continue;
            }
            for injected in [false, true] {
                let due = match adc.trigger(injected) {
                    Some(Trigger::Compare(i, ch)) => self.tim[i].compare_deadline(ch),
                    Some(Trigger::Timer(src)) => src
                        .timer()
                        .and_then(|(i, ch)| self.tim[i].trigger_deadline(ch)),
                    _ => None,
                };
                if let Some(due) = due {
                    next = Some(next.map_or(due, |t: Tick| t.min(due)));
                }
            }
        }
        next
    }

    pub(super) fn trigger_adc(&mut self, matches: impl Fn(Trigger, &[Tim; 4], Tick) -> bool) {
        for i in 0..2 {
            if !self.adc[i].armed() {
                continue;
            }
            for injected in [false, true] {
                if self.adc[i]
                    .trigger(injected)
                    .is_some_and(|src| matches(src, &self.tim, self.now))
                {
                    self.events_dirty.set(true);
                    self.start_adc(i, injected);
                }
            }
        }
    }

    pub(super) fn adc_cc_events(&mut self, index: usize, mask: u8) {
        if mask != 0 {
            self.trigger_adc(
                |src, _, _| matches!(src, Trigger::Compare(i, ch) if i == index && mask & (1 << ch) != 0),
            );
        }
    }

    pub(super) fn adc_exti_events(&mut self) {
        let lines = self.exti.take_adc_events();
        if lines != 0 {
            self.trigger_adc(
                |src, _, _| matches!(src, Trigger::Exti(line) if lines & (1 << line) != 0),
            );
        }
    }
}
