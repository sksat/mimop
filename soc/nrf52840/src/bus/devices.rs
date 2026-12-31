use super::*;
pub(super) const ADC: u32 = 0x40007000;
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Signal {
    pub due: Option<u64>,
    pub events: crate::ip::Events,
    pulses: u32,
}
impl Signal {
    pub fn valid(&self, mask: u32) -> bool {
        self.pulses == 0 && (self.events.flags | self.events.enabled) & !mask == 0
    }
    pub fn raise(&mut self, bits: u32) {
        self.pulses |= bits;
        self.events.flags |= bits;
    }
    fn access(&mut self, o: u32, w: Option<u32>, mask: u32) -> Option<u32> {
        let w = if o == 0x308 && w == Some(!0) {
            Some(mask)
        } else {
            w
        };
        if o == 0x300 && mask != 1 {
            if w.is_some_and(|v| v & !mask != 0) {
                return None;
            }
            return register(&mut self.events.enabled, w, !0);
        }
        if matches!(o, 0x304 | 0x308) && w.is_some_and(|v| v & !mask != 0) {
            return None;
        }
        self.events.access(
            o,
            crate::ip::index(o, 0x100, 32)
                .map(|i| i as u32)
                .filter(|i| mask & (1 << i) != 0),
            w,
        )
    }
}
fn layout(base: u32) -> Option<(usize, u32, u32)> {
    match base {
        ADC => Some((6, 15, 0x3fffff)),
        TEMP => Some((13, 3, 1)),
        RNG => Some((12, 3, 1)),
        WDT => Some((11, 1, 1)),
        _ if PWM.contains(&base) => Some((7 + PWM.iter().position(|&b| b == base)?, 30, 254)),
        _ => None,
    }
}
pub(super) fn endpoint(base: u32, o: u32, task: bool) -> bool {
    let Some((_, tasks, events)) = layout(base) else {
        return false;
    };
    let (offset, mask) = if task { (0, tasks) } else { (0x100, events) };
    crate::ip::index(o, offset, 32).is_some_and(|bit| mask & (1 << bit) != 0)
}
impl Bus {
    pub(super) fn signal(&mut self, i: usize) -> &mut Signal {
        match i {
            6 => &mut self.adc.signal,
            13 => &mut self.temp.signal,
            12 => &mut self.rng.signal,
            11 => &mut self.wdt.signal,
            7..=10 => &mut self.pwm[i - 7].signal,
            _ => unreachable!(),
        }
    }
    fn finish_device(&mut self, i: usize, base: u32) {
        let pulses = std::mem::take(&mut self.signal(i).pulses);
        events::emit(&mut self.events, base + 0x100, pulses);
        self.irq_dirty |= 1 << i;
        if (7..=10).contains(&i) {
            self.pwm_pads();
        }
        self.schedule()
    }
    pub(super) fn device(&mut self, base: u32, o: u32, w: Option<u32>) -> Option<u32> {
        let (i, _, mask) = layout(base)?;
        let result = if (0x100..0x180).contains(&o) || matches!(o, 0x300 | 0x304 | 0x308) {
            self.signal(i).access(o, w, mask)
        } else {
            match base {
                ADC => self.adc.access(self.now, o, w),
                TEMP => self.temp.access(self.now, o, w),
                RNG => self.rng.access(self.now, o, w),
                WDT => self.wdt.access(self.now, o, w),
                _ if PWM.contains(&base) => self.pwm[i - 7].access(self.now, &self.ram, o, w),
                _ => None,
            }
        };
        if result.is_none() {
            let reason = match (base, o) {
                (ADC, 0) => "START state, channel combination or EasyDMA range",
                (ADC, 4) => "SAMPLE before START or during conversion",
                (ADC, 0x510..=0x58c) => {
                    "channel selection, resistor, acquisition time or active configuration"
                }
                (ADC, 0x5f8) => "SAMPLERATE mode or timer interval",
                (WDT, 0x600..=0x61c) => "reload key or disabled request",
                (WDT, 0x504..=0x50c) => "locked configuration or reserved bits",
                (TEMP, 0x520..=0x570) => "calibration coefficient",
                (_, 8 | 12) if PWM.contains(&base) => "SEQSTART state, countertop or EasyDMA range",
                (_, 0x560..=0x56c) if PWM.contains(&base) => "PSEL output pin",
                _ => "register, access direction or value",
            };
            self.failure = Some(format!(
                "unsupported {} {reason} at {:#010x} ({w:?})",
                name(base),
                base + o
            ));
        }
        if w.is_some() {
            self.finish_device(i, base)
        }
        result
    }
    pub(super) fn devices_advance(&mut self, now: u64) {
        if self.temp.signal.due == Some(now) {
            self.temp.advance(now);
            self.finish_device(13, TEMP);
        }
        if self.rng.signal.due == Some(now) {
            self.rng.advance(now);
            self.finish_device(12, RNG);
        }
        if self.wdt.signal.due == Some(now) {
            if self.wdt.advance(now) {
                self.irq_dirty |= 1 << 14;
            }
            self.finish_device(11, WDT);
        }
        for (j, base) in PWM.into_iter().enumerate() {
            let p = &mut self.pwm[j];
            if p.signal.due == Some(now) {
                if p.advance(now, &self.ram).is_none() {
                    p.signal.due = None;
                    self.failure = Some(format!(
                        "PWM{j} invalid sequence or EasyDMA at {:#010x}",
                        base + 0x520
                    ));
                }
                self.finish_device(7 + j, base);
            }
        }
        if self.adc.signal.due == Some(now) {
            if self.adc.advance(now, &self.analog, &mut self.ram).is_none() {
                self.failure = Some("SAADC invalid conversion or EasyDMA at 0x4000762c".into())
            }
            self.finish_device(6, ADC);
        }
    }
}
