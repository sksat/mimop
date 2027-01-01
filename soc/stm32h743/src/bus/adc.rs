//! RM0433 §§8.7, 12.3 and 25. The bus owns clock and trigger routing.
use super::*;
use crate::adc::{Adc, Block as Bank, Block::*, Clocks, Limit, Pad};
const BANKS: [Bank; 2] = [Adc12, Adc3];

#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Port {
    pub(super) model: Adc,

    pub(super) comp: mimop_stm32_common::ip::comp::Pair,
    /// PE8 and PG1, which reach no ADC.
    pub(super) opamp2_minus: [Option<u32>; 2],
    comp_flags: u32,
    comp_af: u32,
    #[serde(skip)]
    pub(super) next: Option<Tick>,
    // Valid only alongside the bus deadline cache.
    #[serde(skip)]
    pub(super) batch_end: std::cell::Cell<Option<Tick>>,
    #[serde(skip)]
    pub(super) watched: u16,
    #[serde(skip)]
    pub(super) lp_mask: u8,
    #[serde(skip)]
    pub(super) dac_mask: u16,
    #[serde(skip)]
    dirty: bool,
    #[serde(skip)]
    dfsdm_lines_live: bool,
    #[serde(skip)]
    sleep_changes: bool,
    #[serde(skip)]
    pub(super) pads: bool,
}

impl Stm32h743Bus {
    /// Drive a pad in millivolts or release it with None.
    pub fn set_adc_pad(&mut self, pad: Pad, mv: Option<u32>) -> Result<(), &'static str> {
        if mv.is_some_and(|v| v > 3300) {
            return Err("ADC pad outside 0..=3300 mV");
        }
        self.adc.model.set_pad(pad, mv, self.now);
        self.update_comp();
        Ok(())
    }
    pub fn set_analog_internal(&mut self, ch: u8, mv: Option<u32>) {
        if (200..205).contains(&ch) {
            self.adc.comp.pads[(ch - 200) as usize] = mv.map(|v| v.min(3300));
        } else if (205..207).contains(&ch) {
            self.adc.opamp2_minus[(ch - 205) as usize] = mv.map(|v| v.min(3300));
        } else {
            self.adc.model.set_internal(ch, mv, self.now);
        }
        self.update_comp();
    }
    pub fn analog_output_millivolts(&self, pin: u8) -> Option<u32> {
        match pin {
            4 | 5 => self.adc.model.dac_pad(usize::from(pin - 4)),
            _ => None,
        }
    }
    pub fn adc_pad(&self, pad: Pad) -> Option<u32> {
        self.adc.model.pad(pad)
    }

    fn adc_clocks(&self, b: Bank) -> Clocks {
        let active = match self.power {
            PowerState::Run => true,
            PowerState::Sleep => self.rcc.sleep_gate(b.gate()),
            PowerState::StopRunD3 => b == Adc3 && self.autonomous(24),
            _ => false,
        };
        if !active || !self.rcc.link_enabled(b.gate()) {
            return Clocks::default();
        }
        Clocks {
            bus: true,
            kernel: self.rcc.adc_ratio(b).ok().flatten(),
            sclk: self.rcc.adc_sclk(b),
        }
    }
    pub(super) fn autonomous(&self, bit: u32) -> bool {
        self.rcc
            .read(crate::rcc::registers::D3AMR)
            .is_some_and(|v| v & (1 << bit) != 0)
    }
    pub(crate) fn adc_changes_in_sleep(&self) -> bool {
        self.adc.sleep_changes
    }
    pub(super) fn valid_adc(&self, t: Tick) -> bool {
        self.adc.model.dfsdm_enabled == self.rcc.dfsdm_enabled()
            && self.adc.model.dfsdm.valid_at(t, self.rcc.dfsdm_enabled())
            && self.adc.comp.valid()
            && self.adc.model.valid(t, BANKS.map(|b| self.adc_clocks(b)))
            && self.adc.model.next_event().is_none_or(|next| next > t)
            && self
                .adc
                .model
                .valid_inputs(self.pmcr, self.rcc.clocks().cpu_hz)
    }
    fn cache_adc_sleep(&mut self) {
        use crate::rcc::registers::{AHB1ENR, AHB4ENR};
        self.adc.sleep_changes = BANKS
            .into_iter()
            .any(|b| self.rcc.link_enabled(b.gate()) && !self.rcc.sleep_gate(b.gate()))
            || BANKS.into_iter().any(|b| self.rcc.link_enabled(b.gate()))
                && [(AHB1ENR, 0), (AHB1ENR, 1), (AHB4ENR, 21)]
                    .into_iter()
                    .any(|gate| self.rcc.link_enabled(gate) && !self.rcc.sleep_gate(gate));
    }
    pub(crate) fn refresh_adc(&mut self) {
        self.cache_adc_sleep();
        if self.rcc.link_reset(crate::dac::GATE) {
            *self.adc.model.dac_mut(self.now) = Default::default();
        }
        self.adc
            .model
            .set_cpu_hz(self.rcc.clocks().cpu_hz, self.now);
        for b in BANKS {
            if self.rcc.link_reset(b.gate()) {
                self.adc.model.reset(b, self.now)
            }
            let clocks = self.adc_clocks(b);
            self.adc.model.set_clocks(b, clocks, self.now);
        }
        let [a, b, c, d] = crate::adc::switches(self.pmcr);
        self.adc.model.set_switches(a, b, c, d, self.now);
        self.adc_changed();
    }
    pub(super) fn reset_adc(&mut self) {
        self.adc.model.reset_opamp(self.now);
        self.reset_comp();
        self.adc.model.reset_vref(self.now);
        *self.adc.model.dac_mut(self.now) = Default::default();
        for b in BANKS {
            self.adc.model.reset(b, self.now)
        }
        self.refresh_adc();
    }
    pub(crate) fn rebuild_adc(&mut self) {
        self.cache_adc_sleep();
        self.adc.dfsdm_lines_live = true;
        self.adc_changed()
    }
    pub(super) fn adc_changed(&mut self) {
        self.update_adc_deadlines(self.now);
    }
    pub(super) fn update_adc_deadlines(&mut self, through: Tick) {
        self.update_comp();
        if self.adc.model.dfsdm_enabled {
            self.analog_breaks();
        }
        self.deadline.set(None);
        self.lines_dirty = true;
        self.adc.dirty = true;
        let dac = self.adc.model.dac();
        let enabled = self.rcc.link_enabled(crate::dac::GATE);
        self.adc.dac_mask = if enabled {
            dac.timers().fold(0, |mask, i| mask | 1 << i)
        } else {
            0
        };
        let old_lp = self.adc.lp_mask;
        self.adc.lp_mask =
            self.adc.model.lptim_mask() | if enabled { dac.low_power_mask() } else { 0 };
        self.adc.next = self
            .adc
            .model
            .next_event()
            .into_iter()
            .chain(
                if self.adc.model.dfsdm_enabled
                    && matches!(self.power, PowerState::Run | PowerState::Sleep)
                {
                    self.adc.model.dfsdm.deadline()
                } else {
                    None
                },
            )
            .chain(dac.deadline())
            .min();
        self.adc.pads = self.adc.model.watches_pads() || enabled && dac.watches_exti9();
        let mask = self.adc.model.watch_mask()
            | self.adc.dac_mask
            | self.blanking().2
            | self.can.watched
            | if self.mux.listens(Some(7), Some(7)) {
                1 << TimId::Tim12 as usize
            } else {
                0
            };
        // Lazy timers can still point at periods before ADSTART. Only subsequent edges count.
        let mut added = mask & !self.adc.watched;
        while added != 0 {
            let i = added.trailing_zeros() as usize;
            self.timer_events.invalidate(1 << i);
            self.timer_lines_dirty |= TimId::ALL[i].irq_mask();
            self.timer_requests.sync(i, &mut self.tim[i], through);
            added &= added - 1;
        }
        self.adc.watched = mask;
        if old_lp != self.adc.lp_mask && self.lptim.configured() {
            self.route_lptim(through);
        }
    }
    pub(crate) fn take_adc_change(&mut self) -> bool {
        std::mem::take(&mut self.adc.dirty)
    }
    pub(crate) fn sample_dfsdm_lines(&mut self) -> bool {
        // A falling gate must release any lines asserted at the previous boundary.
        let enabled = self.adc.model.dfsdm_enabled;
        std::mem::replace(&mut self.adc.dfsdm_lines_live, enabled) || enabled
    }
    pub(super) fn adc_deadline(&self) -> Option<Tick> {
        if self.adc.watched == 0 {
            return self.adc.next;
        }
        self.adc
            .next
            .into_iter()
            .chain(self.blanking().1)
            .chain(self.adc.model.trigger_deadline(&self.tim))
            .chain(
                (self.adc.watched & (1 << TimId::Tim12 as usize) != 0)
                    .then(|| self.tim[TimId::Tim12 as usize].trigger_deadline(None))
                    .flatten(),
            )
            .chain(
                self.adc
                    .model
                    .dac()
                    .timers()
                    .filter(|_| self.adc.dac_mask != 0)
                    .filter_map(|i| self.tim[i].trigger_deadline(None)),
            )
            .chain(
                mimop_stm32_common::boundary::indices(self.can.watched.into())
                    .filter_map(|i| self.tim[i].trigger_deadline(None)),
            )
            .min()
    }
    pub(super) fn advance_adc(&mut self, at: Tick) {
        if self.adc.next == Some(at) {
            self.adc.model.dac_mut(at).complete(at);
            if self.adc.model.dfsdm_enabled
                && matches!(self.power, PowerState::Run | PowerState::Sleep)
            {
                self.adc.model.dfsdm.sync(at);
            }
            // A conversion can rearm a timer. Ignore edges during the SAR phase
            // but retain an edge simultaneous with completion for sync_timers.
            self.update_adc_deadlines(Tick(at.0.saturating_sub(1)));
        }
    }
    pub(super) fn dac_due(&self, at: Tick) -> Tick {
        let c = self.rcc.clocks();
        Tick(at.0.saturating_add(3 * u64::from(c.cpu_hz / c.pclk1_hz.max(1))))
    }
    pub(super) fn dac_edge(&mut self, source: crate::dac::Trigger, at: Tick) {
        self.timer_lines_dirty |= crate::tim::TimId::Tim6.irq_mask();
        let due = self.dac_due(at);
        let dac = self.adc.model.dac_mut(at);
        dac.complete(at);
        if let Err(reason) = dac.trigger(source, due) {
            self.attention.set_unsupported_if_absent(|| reason.into());
        }
    }
    pub(crate) fn calibrating(&self) -> bool {
        self.adc.next.is_some() && self.adc.model.calibrating()
    }
    pub(crate) fn adc_irq(&self, irq: usize) -> bool {
        match irq {
            110..=113 => self.rcc.dfsdm_enabled() && self.adc.model.dfsdm.irq(irq - 110),
            18 => self.adc.model.irq(Adc12),
            127 => self.adc.model.irq(Adc3),
            _ => false,
        }
    }
    pub(crate) fn peek_adc(&self, address: u32, width: usize, now: Tick) -> Option<u32> {
        if width != 4 || address & 3 != 0 {
            return None;
        }
        let Block::Adc(b) = Block::lookup(address) else {
            return None;
        };
        self.adc.model.peek(b, address & 1023, now).ok()
    }
    pub(super) fn read_adc(&mut self, b: Bank, address: u32) -> u32 {
        // RM0433 §25.4. CR is non-consuming. Keep the same clock anchor
        // whether we poll every lap or stop midway through a proven wait.
        let v = if matches!(address, 0x4002_2008 | 0x4002_2108 | 0x5802_6008) {
            self.adc.model.peek(b, address & 1023, self.now)
        } else {
            let v = self.adc.model.read(b, address & 1023, self.now);
            self.adc_changed();
            v
        };
        v.unwrap_or_else(|reason| {
            self.attention
                .set_unsupported_if_absent(|| format!("unsupported: {reason} at {address:#010x}"));
            0
        })
    }
    pub(super) fn write_adc(&mut self, b: Bank, address: u32, v: u32) -> Result<(), &'static str> {
        let result = self.adc.model.write(b, address & 1023, v, !0, self.now);
        self.adc_changed();
        if let Some(limit) = result.map_err(|reason| {
            if reason == "ADC clock stopped" {
                self.rcc.adc_ratio(b).err().unwrap_or(reason)
            } else {
                reason
            }
        })? {
            let text = match limit {
                Limit::Boost => "ADC clock exceeds BOOST limit",
                Limit::Locked => "ADC write to locked configuration",
                Limit::MissingPcsel => "ADC channel missing from PCSEL",
            };
            self.attention
                .push_op_limit((text.into(), format!("at {address:#010x}")));
        }
        // Clearing OVR can immediately expose unread FIFO entries.
        if (0..3).any(|i| self.adc.model.request(i))
            || self.adc.model.cdr2_enabled() && self.adc.model.cdr2_request()
        {
            self.service_dma();
        }
        Ok(())
    }
}

impl Stm32h743Bus {
    pub(super) fn read_comp(&self, o: u32) -> u32 {
        match o {
            0 => self.adc.comp.value | self.adc.comp_flags,
            8 => self.adc.comp_af,
            12 | 16 => self.adc.comp.csr[(o / 4 - 3) as usize],
            _ => 0,
        }
    }
    pub(super) fn write_comp(&mut self, o: u32, v: u32, lanes: u32) -> Result<(), &'static str> {
        match o {
            4 => self.adc.comp_flags &= !(v & lanes),
            8 if (self.adc.comp.csr[0] | self.adc.comp.csr[1]) >> 31 == 0 => {
                self.adc.comp_af = mimop_stm32_common::ip::merge(self.adc.comp_af, v, lanes, 0x7ff);
            }
            12 | 16 => {
                if v & 0xf000000 > 6 << 24 {
                    return Err("unsupported COMP blanking");
                }
                let i = (o / 4 - 3) as usize;
                self.adc
                    .comp
                    .write(i, v, lanes, 0x8f17334f | (i as u32) << 4);
                self.adc_changed();
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn reset_comp(&mut self) {
        self.adc.comp.csr = [0; 2];
        self.adc.comp_flags = 0;
        self.adc.comp_af = 0;
        self.update_comp();
    }
    fn blanking(&self) -> (u32, Option<Tick>, u16) {
        use crate::tim::TimId::*;
        let cfg = self.adc.comp.csr;
        let mut blocked = 0;
        let mut due = None;
        let mut watched = 0;
        if (cfg[0] | cfg[1]) & 0xf000000 != 0 {
            for (i, c) in cfg.into_iter().enumerate() {
                if c & 1 == 0 {
                    continue;
                }
                let sel = (c & 0xf000000) >> 24;
                for (n, (id, ch)) in [
                    (Tim1, 4),
                    (Tim1, 2),
                    (Tim3, 2),
                    (Tim3, 3),
                    (Tim8, 4),
                    (Tim15, 0),
                ]
                .into_iter()
                .enumerate()
                {
                    if sel == n as u32 + 1 {
                        let (high, next) = self.tim[id as usize].blanking(ch);
                        watched |= 1 << id as usize;
                        blocked |= u32::from(high) << i;
                        due = due.into_iter().chain(next).min();
                    }
                }
            }
        }
        (blocked, due, watched)
    }
    pub(super) fn analog_breaks(&mut self) {
        use crate::tim::TimId::*;
        let df = self.adc.model.dfsdm.breaks();
        for (id, shift) in [(Tim1, 0), (Tim8, 2), (Tim15, 0), (Tim16, 1), (Tim17, 2)] {
            let i = id as usize;
            if self.tim[i].analog_break(
                self.adc.comp.value,
                (df >> shift) & if matches!(shift, 0 | 2) { 3 } else { 1 },
                self.now,
            ) {
                self.timer_events.invalidate(1 << i);
                self.lines_dirty = true;
                self.timer_lines_dirty |= id.irq_mask();
                self.deadline.set(None);
            }
        }
    }
    fn update_comp(&mut self) {
        let cfg = self.adc.comp.csr;
        let old = self.adc.comp.value;
        if (cfg[0] | cfg[1]) & 1 == 0 && old == 0 {
            return;
        }
        let [pb2, pe7, pe9, pe10, pe11] = self.adc.comp.pads.map(|v| v.unwrap_or(0));
        let pad = |p| self.adc.model.pad(p).unwrap_or(0);
        let pos = [
            if cfg[0] & 1 << 20 == 0 {
                pad(Pad::Pb0)
            } else {
                pb2
            },
            if cfg[1] & 1 << 20 == 0 { pe9 } else { pe11 },
        ];
        let out1 = self
            .adc
            .model
            .amplifier(0, pad(Pad::Pb0), [pad(Pad::Pc5), pad(Pad::Pa7)])
            .unwrap_or_else(|| pad(Pad::Pc4));
        let minus2 = self.adc.opamp2_minus.map(|v| v.unwrap_or(0));
        let out2 = self.adc.model.amplifier(1, pe9, minus2).unwrap_or(pe7);
        let minus = [[pad(Pad::Pb1), out1], [pe10, out2]];
        let sources = self.adc.model.comp_sources();
        let mut new = 0;
        for (i, c) in cfg.into_iter().enumerate() {
            let sel = (c >> 16 & 7) as usize;
            let neg = match sel {
                0..=3 if (cfg[0] | cfg[1]) & 4 == 0 => 0,
                0..=3 if (cfg[0] | cfg[1]) & 2 == 0 => sources[0],
                0..=3 => sources[0] * (sel as u32 + 1) / 4,
                4 | 5 => sources[sel - 3],
                _ => minus[i][sel - 6],
            };
            let input = if c & 16 != 0 { pos[0] } else { pos[i] };
            let h = 10 * (c >> 8 & 3);
            new |= u32::from(self.adc.comp.sample(i, input, neg, h, c & 8 != 0)) << i;
        }
        new &= !self.blanking().0;
        self.adc.comp.value = new;
        if old != self.adc.comp.value {
            use crate::tim::TimId::*;
            for (id, ch) in [(Tim1, 0), (Tim8, 0), (Tim2, 3), (Tim3, 0)] {
                let i = id as usize;
                if let Some(level) = self.tim[i].comparator_input(ch, self.adc.comp.value) {
                    let captured =
                        self.timer_requests
                            .capture(i, &mut self.tim[i], ch, level, self.now);
                    self.timer_events.invalidate(1 << i);
                    self.timer_lines_dirty |= id.irq_mask();
                    self.adc
                        .model
                        .timer_edges(i, self.tim[i].capture_edges(captured), self.now);
                    self.adc_changed();
                }
            }
            self.lptim.comparators(self.adc.comp.value, self.now);
            self.deadline.set(None);
            self.analog_breaks();
        }
        self.adc.comp_flags |= (!old & new) << 16;
        if old != new {
            self.exti.rtc(old << 20, new << 20);
            self.exti_lines_dirty = true;
            self.lines_dirty = true;
        }
    }
}
