//! CH32 timer with buffered prescaler and independent update/CC lines.
pub(super) const CH1CVR: u32 = 52;
pub(super) const CH2CVR: u32 = 56;
pub(super) const CH3CVR: u32 = 60;
pub(super) const CH4CVR: u32 = 64;
mod output;
const COM: u32 = 32;
const BIF: u32 = 128;
const CC1IF: u32 = 2;
const CC_FLAGS: u32 = 0x1e;
const CEN: u32 = 1;
const UDIS: u32 = 2;
const OPM: u32 = 8;
const DIR: u32 = 16;
const CMS: u32 = 96;
const RPTCR: u32 = 48;
const URS: u32 = 4;
const UIF: u32 = 1;
const OE_MODE: u32 = 1 << 13;
const CTLR1: u32 = 0;
const DMAINTENR: u32 = 0xc;
pub(crate) const INTFR: u32 = 0x10;
const SWEVGR: u32 = 0x14;
pub(crate) const CNT: u32 = 0x24;
const PSC: u32 = 0x28;
const ATRLR: u32 = 0x2c;
const TIF: u32 = 64;
const ECE: u32 = 1 << 14;
const UG: u32 = 1;
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Timer {
    slave: u32,
    trgo: bool,
    itr: bool,
    levels: [bool; 5],
    raw: [bool; 5],
    samples: [u8; 5],
    sample_phase: u8,
    filtering: bool,
    delayed: bool,
    divided_gate: bool,
    held_gate: bool,
    etr_count: u8,
    mode: [u32; 2],
    ccer: u32,
    preload: [u32; 3],
    bdtr: u32,
    out: output::Output,
    shadow: [u32; 4],
    reload: u32,
    ctl: u32,
    repeat: u32,
    remaining: u8,
    psc: u32,
    div: u64,
    phase: u64,
    until_event: u64,
    count: u32,
    arr: u32,
    compare: [u32; 4],
    flags: u32,
    enable: u32,
    requests: u8,
    pub(crate) dma_config: u32,
    signals: u8,
}

impl Default for Timer {
    fn default() -> Self {
        Self {
            slave: 0,
            trgo: false,
            itr: false,
            levels: [false; 5],
            raw: [false; 5],
            samples: [0; 5],
            sample_phase: 0,
            filtering: false,
            delayed: false,
            divided_gate: false,
            held_gate: false,
            etr_count: 0,
            mode: [0; 2],
            ccer: 0,
            preload: [0; 3],
            bdtr: 0,
            out: Default::default(),
            shadow: [0; 4],
            reload: 65535,
            ctl: OE_MODE,
            repeat: 0,
            remaining: 0,
            psc: 0,
            div: 1,
            phase: 0,
            until_event: 0,
            count: 0,
            arr: 65535,
            compare: [0; 4],
            flags: 0,
            enable: 0,
            requests: 0,
            dma_config: 0,
            signals: 0,
        }
    }
}

impl Timer {
    pub fn general() -> Self {
        Self {
            ctl: 0,
            ..Self::default()
        }
    }
    fn mode(&self, c: usize) -> u32 {
        (self.mode[c / 2] >> (8 * (c % 2))) & 255
    }
    fn event(&mut self, flag: u32) {
        self.flags |= flag;
        self.signals |= (flag & CC_FLAGS) as u8;
        if flag == CC1IF && self.out.idle & 0x70 == 0x30 {
            self.signals |= 1;
        }
        let request = if self.out.idle & 8 != 0 {
            if flag == UIF {
                UIF | CC_FLAGS
            } else {
                flag & !CC_FLAGS
            }
        } else {
            flag
        };
        self.requests |= (request & (self.enable >> 8)) as u8;
    }
    fn transfer_control(&mut self) {
        self.mode = [self.preload[0], self.preload[1]];
        self.ccer = self.preload[2];
    }
    fn commute(&mut self) {
        if self.out.idle & 1 != 0 {
            self.transfer_control();
            self.event(COM);
            if self.timed() {
                self.refresh()
            }
        }
    }
    fn trigger_selected(&self) -> bool {
        self.slave & 7 >= 4 || self.out.idle & 5 == 5
    }
    pub fn itr_enabled(&self) -> bool {
        self.trigger_selected() && self.slave & 0x70 < 0x20
    }
    pub fn internal_trigger(&mut self, source: &mut Self) {
        let level = source.trgo;
        let pulse = source.signals & 1 != 0;
        let edge = level != self.itr;
        self.itr = level;
        if pulse && self.out.idle & 4 != 0 {
            self.commute()
        }
        if pulse && self.slave & 7 >= 4 || edge && self.slave & 7 == 5 {
            self.trigger(false, source.itr_enabled());
            if self.timed() {
                self.refresh()
            }
        }
    }
    pub fn master(&mut self) {
        let level = match self.out.idle >> 4 & 7 {
            1 => self.ctl & CEN != 0 && !self.gated(),
            m @ 4..=7 => {
                let c = (m - 4) as usize;
                matches!(self.mode(c) >> 4, 6 | 7) && self.reference(c)
            }
            _ => false,
        };
        if level && !self.trgo {
            self.signals |= 1
        }
        self.trgo = level;
    }
    pub fn take_signals(&mut self) -> u8 {
        std::mem::take(&mut self.signals)
    }
    pub fn requesting(&self) -> bool {
        self.requests != 0
    }
    pub fn take_requests(&mut self) -> u8 {
        std::mem::take(&mut self.requests)
    }
    fn update(&mut self, software: bool) {
        if self.ctl & UDIS != 0 {
            return;
        }
        if !software && self.remaining > 0 {
            self.remaining -= 1;
            return;
        }
        if self.out.idle & 0x70 == 0x20 {
            self.signals |= 1;
        }
        self.auto_output();
        self.remaining = self.repeat as u8;
        if !software || self.ctl & URS == 0 {
            self.event(UIF);
        }
        if self.ctl & OPM != 0 {
            self.ctl &= !CEN;
        }

        self.compare = self.shadow;
        self.arr = self.reload;
        self.div = self.psc as u64 + 1;
    }
    pub fn enabled(&self) -> bool {
        self.ccer & 0x1555 != 0
    }
    /// Whether channel `c` is set up as an input capture.
    pub fn captures(&self, c: usize) -> bool {
        self.mode(c) & 3 != 0
    }
    /// Whether the external trigger clocks or controls the counter.
    pub fn uses_etr(&self) -> bool {
        self.slave & ECE != 0 || self.slave >> 4 & 7 == 7 && self.trigger_selected()
    }
    pub fn capture(&mut self, c: usize, high: bool) {
        if self.filter(c) == 0 {
            self.record(c, high)
        }
    }
    fn record(&mut self, c: usize, high: bool) {
        let cfg = self.ccer >> (4 * c);
        if self.mode(c) & 3 == 1 && cfg & 1 != 0 && high == (cfg & 2 == 0) {
            let bit = CC1IF << c;
            if self.flags & bit != 0 {
                self.flags |= bit << 8;
            }
            self.event(bit);
            self.until_event = 0;
            self.compare[c] = self.count;
            self.shadow[c] = self.count;
        }
    }
    fn supported_slave(v: u32, general: bool) -> bool {
        let ts = v >> 4 & 7;
        let sms = v & 7;
        if v & !0xfff7 != 0 || general && (v & !0x77 != 0 || ts == 7 || matches!(sms, 1..=3)) {
            return false;
        }
        if v & ECE != 0 && (matches!(sms, 1..=3) || ts == 7 && matches!(sms, 4..=6)) {
            return false;
        }
        sms < 4 || !general && ts < 2 || ts >= 4 && !(sms == 5 && ts == 4)
    }
    pub fn level(&self, c: usize) -> bool {
        self.levels[c]
    }
    pub fn sampling(&self) -> bool {
        self.slave != 0 || self.filtering || self.out.idle & 5 == 5
    }

    fn input_level(&self, c: usize) -> bool {
        self.levels[c]
            ^ (c == 4 && self.slave & 0x8000 != 0)
            ^ (c < 2 && self.ccer & (2 << (4 * c)) != 0)
    }
    fn gated(&self) -> bool {
        if self.delayed && self.slave & 7 == 5 {
            return self.held_gate;
        }
        self.raw_gate()
    }
    fn raw_gate(&self) -> bool {
        self.slave & 7 == 5
            && !match self.slave >> 4 & 7 {
                0 | 1 => self.itr,
                7 if self.slave & 0x3000 != 0 => self.divided_gate,
                ts => self.input_level(match ts {
                    5 => 0,
                    6 => 1,
                    _ => 4,
                }),
            }
    }
    fn internal(&self) -> bool {
        self.slave == 0
            || self.slave & ECE == 0 && matches!(self.slave & 7, 0 | 4..=6) && !self.gated()
    }
    fn initialize(&mut self) {
        if self.out.idle & 0x70 == 0 {
            self.signals |= 1;
        }
        self.phase = 0;
        self.update(true);
        if self.ctl & CMS != 0 {
            self.ctl &= !DIR;
        }
        self.count = if self.ctl & DIR != 0 { self.arr } else { 0 };
    }
    fn clock_edge(&mut self, general: bool) {
        if !self.gated() {
            self.count_cycles(1, general);
        }
    }
    fn filter(&self, c: usize) -> u32 {
        if c == 4 {
            self.slave >> 8 & 15
        } else if self.mode(c) & 3 == 1 {
            self.mode(c) >> 4
        } else {
            0
        }
    }
    fn filter_params(&self, c: usize) -> (u8, u8) {
        let f = self.filter(c) as usize;
        let div = [1, 1, 1, 1, 2, 2, 4, 4, 8, 8, 16, 16, 16, 32, 32, 32][f];
        let n = [1, 2, 4, 8, 6, 8, 6, 8, 6, 8, 5, 6, 8, 5, 6, 8][f];
        (
            if f < 4 {
                div
            } else {
                div << ((self.ctl >> 8) & 3)
            },
            n,
        )
    }
    fn sample_due(&self) -> u64 {
        let mut due = u64::MAX;
        for c in 0..5 {
            if self.raw[c] != self.levels[c] || self.samples[c] != 0 {
                let (div, _) = self.filter_params(c);
                due = due.min((div - self.sample_phase % div) as u64);
            }
        }
        due
    }
    pub fn sample(&mut self, levels: [bool; 5], general: bool) {
        self.raw = levels;
        for (c, high) in levels.into_iter().enumerate() {
            if self.filter(c) == 0 {
                self.samples[c] = 0;
                if self.levels[c] != high {
                    self.transition(c, high, general);
                }
            }
        }
        if self.timed() {
            self.refresh();
        }
    }
    fn transition(&mut self, c: usize, high: bool, general: bool) {
        let sms = self.slave & 7;
        let ts = self.slave >> 4 & 7;
        self.until_event = 0;
        self.levels[c] = high;
        if c < 4 && self.filter(c) != 0 {
            self.record(c, high);
        }
        if c == 2 || c == 3 {
            return;
        }
        let rising = self.input_level(c);
        let c = if c == 4 { 2 } else { c };
        if (1..=3).contains(&sms) {
            if c < 2 && (sms == 3 || sms == 2 - c as u32) {
                let down = (self.input_level(0) == self.input_level(1)) ^ (c == 1);
                self.ctl = (self.ctl & !DIR) | if down { DIR } else { 0 };
                self.clock_edge(general);
            }
            return;
        }
        if c == 2 && ts == 7 && sms == 5 && self.slave & 0x3000 != 0 {
            if !rising {
                return;
            }
            let div = 1 << (self.slave >> 12 & 3);
            self.etr_count = (self.etr_count + 1) & (div - 1);
            if self.etr_count == 0 {
                self.divided_gate = true;
            } else if self.etr_count == div / 2 && self.divided_gate {
                self.divided_gate = false;
            } else {
                return;
            }
            self.trigger(general, false);
            return;
        }
        if c == 2 && rising {
            let mask = (1 << (self.slave >> 12 & 3)) - 1;
            self.etr_count = (self.etr_count + 1) & mask;
            if self.etr_count != 0 {
                return;
            }
            if self.slave & ECE != 0 {
                self.clock_edge(general);
            }
        }
        if self.out.idle & 4 != 0 && (ts == 4 && c == 0 || ts == 5 + c as u32 && rising) {
            self.commute();
        }
        if sms < 4 || !((ts == 4 && c == 0) || (ts == 5 + c as u32 && (rising || sms == 5))) {
            return;
        }
        self.trigger(general, false);
    }
    fn trigger(&mut self, general: bool, feedback: bool) {
        if feedback || self.slave & 128 != 0 {
            if !self.delayed {
                self.held_gate = !self.raw_gate();
            }
            self.delayed = true;
            return;
        }
        self.apply_trigger(general);
    }
    fn apply_trigger(&mut self, general: bool) {
        self.until_event = 0;
        self.event(TIF);
        match self.slave & 7 {
            4 => self.initialize(),
            6 => self.ctl |= CEN,
            7 if self.slave & ECE == 0 => self.clock_edge(general),
            _ => {}
        }
    }

    fn boundary(&self) -> u32 {
        let distance = if self.ctl & DIR != 0 {
            self.count
        } else {
            self.arr - self.count
        };
        if self.ctl & CMS == 0 {
            distance + 1
        } else {
            distance.max(1)
        }
    }

    /// HCLK cycles until the next counter event, or u64::MAX if idle.
    pub fn next(&self) -> u64 {
        if self.delayed {
            return 1;
        }
        let counter = if self.internal() {
            self.counter_next()
        } else {
            u64::MAX
        };
        let counter = if self.timed() {
            counter.min(self.output_due())
        } else {
            counter
        };
        if self.filtering {
            counter.min(self.sample_due())
        } else {
            counter
        }
    }
    fn counter_next(&self) -> u64 {
        if self.until_event != 0 {
            self.until_event
        } else {
            self.distance()
        }
    }
    fn distance(&self) -> u64 {
        if self.ctl & CEN == 0 || self.arr == 0 {
            return u64::MAX;
        }
        let mut ticks = self.boundary();
        if self.ctl & DIR == 0 {
            for &c in &self.compare {
                if c > self.count {
                    ticks = ticks.min(c - self.count);
                }
            }
        } else {
            for &c in &self.compare {
                if c < self.count {
                    ticks = ticks.min(self.count - c);
                }
            }
        }
        ticks as u64 * self.div - self.phase
    }

    /// Apply elapsed HCLK cycles.
    pub fn advance(&mut self, cycles: u64, general: bool) {
        if self.delayed && cycles != 0 {
            self.advance_inputs(1, general);
            self.delayed = false;
            self.apply_trigger(general);
            if self.timed() {
                self.elapse(1);
                self.refresh();
            }
            if cycles > 1 {
                self.advance(cycles - 1, general);
            }
            return;
        }
        if self.slave == 0 && !self.filtering && !self.timed() && cycles < self.until_event {
            self.until_event -= cycles;
            self.phase += cycles;
            let steps = (self.phase / self.div) as u32;
            self.phase %= self.div;
            if self.ctl & DIR == 0 {
                self.count += steps;
            } else {
                self.count -= steps;
            }
            return;
        }
        if !self.timed() {
            self.advance_inputs(cycles, general);
            return;
        }
        let mut left = cycles;
        while left != 0 {
            let span = left.min(self.next());
            self.elapse(span);
            self.advance_inputs(span, general);
            self.refresh();
            left -= span;
        }
    }
    fn advance_inputs(&mut self, cycles: u64, general: bool) {
        if !self.filtering {
            if self.internal() {
                self.count_cycles(cycles, general);
            }
            return;
        }
        let mut left = cycles;
        while left > 0 {
            let due = self.sample_due();
            let span = due.min(left);
            if self.internal() {
                self.count_cycles(span, general);
            }
            left -= span;
            self.sample_phase = self.sample_phase.wrapping_add(span as u8);
            if span == due {
                for c in 0..5 {
                    let (div, n) = self.filter_params(c);
                    if !self.sample_phase.is_multiple_of(div) {
                        continue;
                    }
                    if self.raw[c] == self.levels[c] {
                        self.samples[c] = 0;
                        continue;
                    }
                    self.samples[c] += 1;
                    if self.samples[c] >= n {
                        self.samples[c] = 0;
                        self.transition(c, self.raw[c], general);
                    }
                }
            }
        }
    }
    fn count_cycles(&mut self, mut cycles: u64, general: bool) {
        while cycles > 0 && self.ctl & CEN != 0 && self.arr != 0 {
            let due = self.counter_next();
            let span = cycles.min(due);
            self.until_event = due - span;
            cycles -= span;
            self.phase += span;
            let ticks = (self.phase / self.div) as u32;
            self.phase %= self.div;
            let down = self.ctl & DIR != 0;
            let cms = self.ctl & CMS;
            if span == due && ticks == self.boundary() {
                self.update(false);
                if cms != 0 {
                    self.ctl ^= DIR;
                }
                self.count = if self.ctl & DIR != 0 { self.arr } else { 0 };
            } else if down {
                self.count -= ticks
            } else {
                self.count += ticks
            }
            // Qualify the match by the direction of the step that reached it.
            if span == due && (cms == 0 || cms & (if down { 32 } else { 64 }) != 0) {
                for i in 0..if general { 2 } else { 4 } {
                    let v = self.compare[i];
                    if self.count == v && self.mode(i) & 3 != 1 {
                        self.event(CC1IF << i)
                    }
                }
            }
        }
    }

    pub fn trigger_irq(&self) -> bool {
        self.flags & self.enable & (TIF | COM) != 0
    }
    pub fn irqs(&self) -> (bool, bool) {
        let pending = self.flags & self.enable;
        (pending & UIF != 0, pending & CC_FLAGS != 0)
    }

    /// Read or write a register or memory location in little-endian order.
    pub fn access(&mut self, i: usize, a: u32, w: Option<u32>) -> Result<u32, String> {
        if w.is_some() {
            self.until_event = 0;
        }
        let v = w.unwrap_or(0);
        let general = i == 2;
        let channels = if general { 0x33 } else { 0x3fff };
        let w = if !general && v <= 65535 {
            w.map(|value| self.protected_write(a, value))
        } else {
            w
        };
        let mask = TIF | if general { 7 } else { 0x7fbf };
        let staging = self.out.idle & 1 != 0;
        let reg = match a {
            24 | 28
                if (!general || a == 24)
                    && v <= 65535
                    && [v & 255, v >> 8].iter().all(|m| {
                        *m & 15 == 1 || matches!(*m, 0 | 1 | 8 | 0x60 | 0x68 | 0x70 | 0x78)
                    }) =>
            {
                &mut self.mode[((a - 24) / 4) as usize]
            }
            32 if v & !channels == 0 => &mut self.ccer,
            4 if !general && v & !0x7f3d == 0 => {
                if let Some(val) = w {
                    if self.out.idle & 1 == 0 && val & 1 != 0 {
                        self.preload = [self.mode[0], self.mode[1], self.ccer];
                    } else if self.out.idle & 1 != 0 && val & 1 == 0 {
                        self.transfer_control();
                    }
                }
                &mut self.out.idle
            }
            SWEVGR if !general && v == COM => {
                self.commute();
                return Ok(0);
            }
            68 if !general && v <= 65535 => &mut self.bdtr,
            SWEVGR if v == TIF => {
                self.event(TIF);
                return Ok(0);
            }
            SWEVGR if !general && v == BIF => {
                self.trip();
                return Ok(0);
            }

            8 if Self::supported_slave(v, general)
                && (v & 7 < 4 || v & 0x70 >= 0x40 || v & 0x70 == if i == 0 { 16 } else { 0 })
                && !(matches!(v & 7, 1..=3) && self.ctl & CMS != 0) =>
            {
                if w.is_some() {
                    self.delayed = false;
                    self.divided_gate = false;
                    self.etr_count = 0;
                }
                &mut self.slave
            }
            RPTCR if !general && v <= 255 => &mut self.repeat,
            CTLR1
                if v & 0x300 != 0x300
                    && v & !(if general { 0x38f } else { OE_MODE | 0x3ff }) == 0 =>
            {
                if let Some(mut val) = w {
                    if self.ctl & CEN != 0 && self.ctl & CMS == 0 && val & CMS != 0 {
                        return Err(format!(
                            "TIM{} cannot enter center mode while enabled",
                            i + 1
                        ));
                    }
                    if matches!(self.slave & 7, 1..=3) && val & CMS != 0 {
                        return Err("encoder requires edge alignment".into());
                    }
                    if val & CMS != 0 || matches!(self.slave & 7, 1..=3) {
                        val = (val & !DIR) | (self.ctl & DIR);
                    }
                    self.ctl = val;
                }
                return Ok(self.ctl);
            }
            0x48 if !general && v & !0x1f1f == 0 => &mut self.dma_config,
            DMAINTENR if v & !mask == 0 => &mut self.enable,
            INTFR => {
                if w.is_some() {
                    self.flags &= v
                }
                return Ok(self.flags);
            }
            SWEVGR if v == UG => {
                self.initialize();
                if self.timed() {
                    self.refresh()
                }
                return Ok(0);
            }
            CNT if v <= self.arr => &mut self.count,
            PSC => &mut self.psc,
            ATRLR if v <= 65535 && (w.is_none() || self.ctl & 128 != 0 || v >= self.count) => {
                if w.is_some() && self.ctl & 128 == 0 {
                    self.arr = v & 65535;
                }
                &mut self.reload
            }
            CH1CVR | CH2CVR | CH3CVR | CH4CVR if v <= 65535 && (!general || a <= 56) => {
                let c = ((a - CH1CVR) / 4) as usize;
                if self.mode(c) & 3 == 1 {
                    if w.is_some() {
                        return Err(format!("TIM{} capture register is read only", i + 1));
                    }
                    self.flags &= !(CC1IF << c);
                }
                if w.is_some() && self.mode(c) & 8 == 0 {
                    self.compare[c] = v;
                }
                &mut self.shadow[c]
            }
            _ => return Err(format!("unsupported TIM{} +{a:#x} value {v:#x}", i + 1)),
        };
        let value = if matches!(a, 24 | 28 | 32) && staging {
            let index = ((a - 24) / 4) as usize;
            if let Some(val) = w {
                // Keep input filter fields and channel 4 live.
                let mask = if a == 32 {
                    0x555
                } else {
                    (if val & 3 == 0 { 0x70 } else { 0 })
                        | (if a == 24 && val & 0x300 == 0 {
                            0x7000
                        } else {
                            0
                        })
                };
                self.preload[index] = val;
                *reg = *reg & mask | val & !mask;
            }
            self.preload[index]
        } else {
            if let Some(val) = w {
                *reg = val & 65535
            }
            *reg
        };
        if w.is_some() && matches!(a, 8 | 24 | 28) {
            self.filtering = (0..5).any(|c| self.filter(c) != 0);
            match a {
                8 => self.samples[4] = 0,
                24 => self.samples[..2].fill(0),
                _ => self.samples[2..4].fill(0),
            }
        }
        if w.is_some() && self.timed() {
            self.refresh()
        }
        Ok(value)
    }
}

impl Timer {
    pub(crate) fn valid_state(&self, general: bool) -> bool {
        self.ctl & !(0x3ff | OE_MODE) == 0
            && self.ctl & 0x300 != 0x300
            && self.filtering == (0..5).any(|c| self.filter(c) != 0)
            && self.samples.iter().all(|&v| v < 8)
            && Self::supported_slave(self.slave, general)
            && (!general
                || self.ctl & (CMS | DIR | OE_MODE) == 0 && self.repeat == 0 && self.remaining == 0)
            && (self.ctl & CMS == 0 || !matches!(self.slave & 7, 1..=3))
            && self.preload.iter().all(|&v| v <= 65535)
            && self.etr_count < 8
            && self.output_valid(general)
            && self.repeat <= 255
            && self.flags & !(BIF | COM | TIF | UIF | CC_FLAGS | (CC_FLAGS << 8)) == 0
            && self.enable & !(if general { 0x47 } else { 0x7fff }) == 0
            && self.dma_config & !0x1f1f == 0
            && self.requests & !0x7f == 0
            && self.count <= self.arr
            && self.arr <= 65535
            && self.reload <= 65535
            && self.shadow.iter().all(|&v| v <= 65535)
            && self.psc <= 65535
            && self.compare.iter().all(|&v| v <= 65535)
            && (1..=65536).contains(&self.div)
            && self.phase < self.div
            && (self.until_event == 0 || self.until_event == self.distance())
    }
}

// RM §§12.4.2, 12.4.5–6. Only complementary channels wait for COM.
#[test]
fn commutation() {
    let mut t = Timer::default();
    for (off, v) in [
        (0, 1),
        (68, 0x8000),
        (4, 5),
        (24, 0x60),
        (28, 0x6000),
        (32, 0x1001),
        (52, 4),
        (64, 4),
        (12, 0x2020),
    ] {
        t.access(0, off, Some(v)).unwrap();
    }
    assert_eq!(t.output(0, true), None);
    assert_eq!(t.output(3, true), Some(true));
    t.access(0, SWEVGR, Some(32)).unwrap();
    assert!(t.trigger_irq());
    assert_eq!(t.take_requests(), 32);
    assert_eq!(t.output(0, true), Some(true));
    t.access(0, INTFR, Some(0)).unwrap();
    t.access(0, 24, Some(0x70)).unwrap();
    t.access(0, 8, Some(0x55)).unwrap();
    assert_eq!(t.output(0, true), Some(true));
    t.transition(0, true, false);
    assert_eq!(t.output(0, true), Some(false));
    assert!(t.trigger_irq());
    assert_eq!(t.take_requests(), 32);
    t.access(0, INTFR, Some(0)).unwrap();
    t.transition(0, false, false);
    assert!(!t.trigger_irq());
}

// RM §12.4.3 and figure 12-15. MSM synchronizes start on the following clock.
#[test]
fn synchronized_trigger_and_divided_gate() {
    let mut t = Timer::default();
    t.access(0, 8, Some(0xd6)).unwrap();
    t.transition(0, true, false);
    assert_eq!(t.ctl & CEN, 0);
    assert_eq!(t.next(), 1);
    t.advance(1, false);
    assert_ne!(t.ctl & CEN, 0);
    t.access(0, 8, Some(0x1075)).unwrap();
    for expected in [0, 3, 3, 6] {
        t.transition(4, true, false);
        t.transition(4, false, false);
        t.advance(3, false);
        assert_eq!(t.count, expected);
    }
}
