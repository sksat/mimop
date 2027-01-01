use super::*;

pub(super) const ADC: u32 = 512;
const TKEY: u32 = 1 << 24;
const START: u32 = 1 << 22;
const DIVIDERS: [u32; 16] = [
    0, 1, 257, 19, 20, 53, 38, 55, 56, 73, 74, 91, 92, 109, 110, 127,
];
const JSTART: u32 = 1 << 21;
const SCAN: u32 = 1 << 8;
const AUTO: u32 = 1 << 10;
const DISC: u32 = 1 << 11;
const JDISC: u32 = 1 << 12;
const EOC: u32 = 2;
const JEOC: u32 = 4;
const CONT: u32 = 2;
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Adc {
    charge_offset: u8,
    charging: bool,
    touch_mv: Option<u32>,
    status: u32,
    ctl: u32,
    config: u32,
    sample: [u32; 2],
    regular: [u32; 3],
    injected: u32,
    offset: [u32; 4],
    pub(super) windows: [u32; 3],
    high: u32,
    low: u32,
    pub(super) clock: u32,
    result: u32,
    data: [u32; 4],
    rank: [usize; 2],
    group: usize,
    resume: bool,
    dma: bool,
    pub(super) pending: Option<(u64, u32)>,
}
impl Default for Adc {
    fn default() -> Self {
        Self {
            charge_offset: 0,
            charging: false,
            touch_mv: None,
            status: 0,
            ctl: 0,
            config: 0,
            sample: [0; 2],
            regular: [0; 3],
            injected: 0,
            offset: [0; 4],
            windows: [0xfff0000; 3],
            high: 4095,
            low: 0,
            clock: 3,
            result: 0,
            data: [0; 4],
            rank: [0; 2],
            group: 0,
            resume: false,
            dma: false,
            pending: None,
        }
    }
}
impl Adc {
    pub(super) fn due(&self) -> u64 {
        self.pending.map_or(u64::MAX, |p| p.0)
    }
    pub(super) fn request(&self) -> bool {
        self.config & 256 != 0 && self.dma
    }
    pub(super) fn read_data(&mut self) -> u32 {
        self.status &= !EOC;
        self.dma = false;
        self.result
    }
    pub(super) fn irq(&self) -> bool {
        self.status & EOC != 0 && self.ctl & 32 != 0
            || self.status & 1 != 0 && self.ctl & 64 != 0
            || self.status & JEOC != 0 && self.ctl & 128 != 0
    }
    fn divider(&self) -> u64 {
        // The reset encoding is absent from the RM divider table.
        if self.clock & 511 == 3 {
            4
        } else {
            1 + DIVIDERS
                .iter()
                .position(|&v| v == self.clock & 511)
                .unwrap() as u64
        }
    }
    fn length(&self, g: usize) -> usize {
        if self.ctl & (SCAN | DISC | JDISC) == 0 {
            1
        } else if g == 0 {
            1 + (self.regular[2] >> 20) as usize
        } else {
            1 + (self.injected >> 20) as usize
        }
    }
    fn channel(&self) -> usize {
        let i = self.rank[self.group];
        if self.group == 0 {
            ((self.regular[i / 6] >> (5 * (i % 6))) & 31) as usize
        } else {
            ((self.injected >> (5 * (i + 3 - (self.injected >> 20) as usize))) & 31) as usize
        }
    }
    fn valid_sequence(v: u32, n: usize) -> bool {
        (0..n).all(|i| matches!(v >> (5 * i) & 31, 0..=13 | 15))
    }
    pub(super) fn valid(&self) -> bool {
        self.group < 2
            && self.regular[2] < 1 << 24
            && self.injected < 1 << 22
            && self
                .regular
                .iter()
                .enumerate()
                .all(|(i, &v)| Self::valid_sequence(v, if i == 2 { 4 } else { 6 }))
            && Self::valid_sequence(self.injected, 4)
            && (0..2).all(|i| self.rank[i] < self.length(i))
            && (self.clock & 511 == 3 || DIVIDERS.contains(&(self.clock & 511)))
            && (!self.charging || self.pending.is_some() && self.ctl & TKEY != 0 && self.group == 0)
            && self.status & !31 == 0
            && self.ctl & !(TKEY | 0xc0ffef) == 0
            && self.config & !0x1ef903 == 0
            && self.windows.iter().all(|w| w & !0x0fff0fff == 0)
            && self.clock & !0xff3ff == 0
            && self.high <= 4095
            && self.low <= 4095
            && self.offset.iter().all(|&v| v <= 4095)
            && self.data.iter().all(|&v| v <= 65535)
            && self
                .pending
                .is_none_or(|(_, v)| v <= 4095 && self.config & 1 != 0)
            && self.result <= 65535
    }
}
impl Fabric {
    pub(super) fn adc_triggers(&mut self) {
        for i in 0..2 {
            if self.running(i) {
                self.tim[i].master()
            }
        }
        if self.running(0) && self.running(1) {
            let [a, b, _] = &mut self.tim;
            if a.itr_enabled() && b.itr_enabled() {
                a.internal_trigger(b);
                b.internal_trigger(a);
            } else if a.itr_enabled() {
                a.internal_trigger(b);
                a.master()
            } else if b.itr_enabled() {
                b.internal_trigger(a);
                b.master()
            }
        }
        let [t1, t2, t3] = self.tim.each_mut().map(Timer::take_signals);
        let ext = std::mem::take(&mut self.exti.pulses);
        let cfg = self.adc.config;
        if self.apb2 & ADC == 0 || cfg & 1 == 0 {
            return;
        }
        // RM tables 10-1 and 10-2 use different sources for each group.
        let regular = [
            t1 & 1,
            t1 & 2,
            t1 & 4,
            t2 & 1,
            t2 & 2,
            t3 & 2,
            (ext >> 11 & 1) as u8,
            0,
        ];
        let injected = [
            t1 & 8,
            t1 & 16,
            t2 & 8,
            t2 & 16,
            t2 & 4,
            t3 & 4,
            (ext >> 15 & 1) as u8,
            0,
        ];
        if cfg & 0x100000 != 0 && regular[(cfg >> 17 & 7) as usize] != 0 {
            self.adc_trigger(0);
        }
        if cfg & 0x8000 != 0 && injected[(cfg >> 12 & 7) as usize] != 0 {
            self.adc_trigger(1);
        }
    }
    fn adc_begin(&mut self, g: usize, switch: bool) {
        let a = &mut self.adc;
        a.group = g;
        let c = a.channel();
        let sample = (a.sample[c / 10] >> (3 * (c % 10))) & 7;
        let div = a.divider();
        let extra = if switch {
            match div {
                2 => 2,
                4..=8 => 1,
                _ => 0,
            }
        } else {
            0
        };
        let mut mv = if c == 15 {
            1200
        } else {
            a.touch_mv.take().or(self.analog[c]).unwrap_or(0)
        };
        if self.g8u6 && c == 10 {
            mv = if self.pads[1][9].high { mv / 2 } else { 0 };
        }
        let end = self.cycles + (17 + u64::from(sample) + extra) * div;
        a.status |= 16 >> g;
        mv = self.amplified(c).unwrap_or(mv);
        self.adc.pending = Some((end, (mv.min(3300) * 4095 + 1650) / 3300));
    }
    fn adc_trigger(&mut self, g: usize) {
        let a = &mut self.adc;
        if a.pending.is_some() {
            if a.group == g {
                return;
            }
            a.resume = true;
            if g == 0 {
                return;
            }
        }
        self.adc_begin(g, false);
    }
    pub(super) fn adc_event(&mut self) -> bool {
        let a = &mut self.adc;
        if a.due() > self.cycles {
            return false;
        }
        if a.charging {
            a.charging = false;
            let end = a.due() + 13 * a.divider();
            self.adc_begin(0, false);
            self.adc.pending.as_mut().unwrap().0 = end;
            return false;
        }
        let (_, value) = a.pending.take().unwrap();
        let g = a.group;
        if a.ctl & (0x800000 >> g) != 0
            && (a.ctl & 512 == 0 || a.channel() == (a.ctl & 15) as usize)
        {
            let index = if a.clock & 512 != 0 { a.channel() } else { 0 };
            let window = match index {
                0 => a.low..=a.high,
                1..=3 => {
                    let thresholds = a.windows[index - 1];
                    (thresholds & 4095)..=(thresholds >> 16)
                }
                _ => 0..=4095,
            };
            if !window.contains(&value) {
                a.status |= 1;
                a.clock |= 1 << (16 + index);
                if a.clock & (4096 << index) != 0 {
                    return true;
                }
            }
        }
        if g == 0 {
            a.result = if a.config & 2048 != 0 {
                value << 4
            } else {
                value
            };
            a.dma = a.config & 256 != 0;
        } else {
            let i = a.rank[1];
            a.data[i] = value.wrapping_sub(a.offset[i]) & 65535;
        }
        a.rank[g] += 1;
        let last = a.rank[g] == a.length(g);
        let disc = a.ctl & (DISC << g) != 0;
        if last {
            a.rank[g] = 0;
            a.status |= if g == 1 { JEOC | EOC } else { EOC };
        } else if !disc || !a.rank[g].is_multiple_of(1 + ((a.ctl >> 13) & 7) as usize) {
            self.adc_begin(g, false);
            return false;
        }
        if g == 0 && a.ctl & AUTO != 0 {
            a.resume = a.config & CONT != 0;
            self.adc_begin(1, true);
        } else if g == 1 && a.resume {
            a.resume = false;
            self.adc_begin(0, true);
        } else if a.config & CONT != 0 && (g == 0 || a.ctl & AUTO == 0) {
            self.adc_begin(g, false);
        }
        false
    }
    pub(super) fn adc_access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or_default();
        let adc = &mut self.adc;
        if adc.charging && w.is_some() && a != 0 {
            return Err("ADC1 configuration during touch sampling".into());
        }
        let reg = match a {
            60 if w.is_some() && v <= 255 => {
                adc.charge_offset = v as u8;
                return Ok(0);
            }
            76 if w.is_some() && v <= 255 && adc.ctl & TKEY != 0 => {
                if adc.pending.is_some()
                    || adc.config & (CONT | 1 | 0x108000) != 1
                    || adc.ctl & (SCAN | DISC | JDISC | AUTO) != 0
                {
                    return Err("TKEY requires idle single-channel ADC1".into());
                }
                let channel = (adc.regular[0] & 31) as usize;
                if channel >= 14 {
                    return Err("TKEY requires an external channel".into());
                }
                let code = (adc.sample[channel / 10] >> (3 * (channel % 10))) & 7;
                let charge = [4, 6, 8, 10, 5, 7, 9, 11][code as usize];
                let discharge = u64::from(v) * adc.divider();
                let charge = charge as u64 * adc.divider() + u64::from(adc.charge_offset);
                let mut samples = self
                    .touch
                    .iter()
                    .filter(|s| usize::from(s.0) == channel)
                    .peekable();
                adc.touch_mv = if samples.peek().is_some() {
                    Some(
                        samples
                            .find(|s| (s.1, s.2) == (discharge, charge))
                            .ok_or("missing TKEY measurement for configured timing")?
                            .3,
                    )
                } else {
                    None
                };
                adc.group = 0;
                adc.rank[0] = 0;
                adc.charging = true;
                adc.pending = Some((self.cycles + discharge + charge, 0));
                return Ok(0);
            }
            0 => {
                if w.is_some() {
                    adc.status &= v;
                    if v & EOC == 0 {
                        adc.dma = false;
                    }
                }
                return Ok(adc.status);
            }
            4 if v & !(TKEY | 0xc0ffef) == 0 && (v & (AUTO | DISC | JDISC)).count_ones() <= 1 => {
                if w.is_some() {
                    if v & AUTO != 0 && adc.config & 0x8000 != 0
                        || v & (DISC | JDISC) != 0 && adc.config & CONT != 0
                    {
                        return Err("ADC1 incompatible group modes".into());
                    }
                    if adc.pending.is_some() && (v ^ adc.ctl) & (SCAN | DISC | JDISC | AUTO) != 0 {
                        return Err("ADC1 active mode change".into());
                    }
                    if (v ^ adc.ctl) & (SCAN | DISC | JDISC) != 0 {
                        adc.rank = [0; 2];
                    }
                }
                &mut adc.ctl
            }
            8 if v & !(0x1ef903 | START | JSTART) == 0 => {
                if w.is_none() {
                    return Ok(adc.config);
                }
                if v & START != 0 && v & 0x1e0001 != 0x1e0001
                    || v & JSTART != 0 && v & 0xf001 != 0xf001
                    || v & 0x8000 != 0 && adc.ctl & AUTO != 0
                    || v & CONT != 0 && adc.ctl & (DISC | JDISC) != 0
                {
                    return Err(format!("ADC1 trigger configuration {v:#x}"));
                }
                let start = v & START != 0 || v & 1 != 0 && v == adc.config;
                adc.config = v & !(START | JSTART);
                if v & 1 == 0 {
                    adc.pending = None;
                    adc.resume = false;
                    adc.rank = [0; 2];
                }
                if start {
                    self.adc_trigger(0)
                }
                if v & JSTART != 0 {
                    self.adc_trigger(1)
                }
                return Ok(self.adc.config);
            }
            12 if v < 1 << 24 => &mut adc.sample[1],
            16 if v < 1 << 30 => &mut adc.sample[0],
            20 | 24 | 28 | 32 if v <= 4095 => &mut adc.offset[((a - 20) / 4) as usize],
            36 if v <= 4095 => &mut adc.high,
            40 if v <= 4095 => &mut adc.low,
            44 | 48 | 52 | 56
                if v < (1
                    << match a {
                        44 => 24,
                        56 => 22,
                        _ => 30,
                    })
                    && Adc::valid_sequence(v, if a == 44 || a == 56 { 4 } else { 6 }) =>
            {
                let g = usize::from(a == 56);
                let slot = if g == 1 {
                    &mut adc.injected
                } else {
                    &mut adc.regular[((52 - a) / 4) as usize]
                };
                if w.is_none() {
                    return Ok(*slot);
                }
                *slot = v;
                adc.rank[g] = 0;
                if adc.pending.is_some() {
                    adc.resume = false;
                    self.adc_begin(g, false);
                }
                return Ok(v);
            }
            60 | 64 | 68 | 72 if w.is_none() => return Ok(adc.data[((a - 60) / 4) as usize]),
            76 if w.is_none() => return Ok(adc.read_data()),
            84 | 88 | 92 if v & !0x0fff0fff == 0 => &mut adc.windows[((a - 84) / 4) as usize],
            80 if v & !0xff3ff == 0 && (v & 511 == 3 || DIVIDERS.contains(&(v & 511))) => {
                if w.is_some() {
                    adc.clock = v & 0xf3ff | adc.clock & v & 0xf0000;
                }
                return Ok(adc.clock);
            }
            _ => return Err(format!("unsupported ADC1 +{a:#x} {w:x?}")),
        };
        if w.is_some() {
            *reg = v;
        }
        Ok(*reg)
    }
}
