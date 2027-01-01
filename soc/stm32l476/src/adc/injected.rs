//! RM0351 §§18.4.18–21. Both groups use the same sampling capacitor and SAR.
use super::*;

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Injection {
    pub active: bool,
    pub resume: bool,
    pub rank: u32,
    pub queue: mimop_stm32_common::ip::adc::InjectedQueue,
    pub last: usize,
    pub saved_sum: u32,
    pub saved_samples: u32,
}

impl Unit {
    pub(super) fn injected_source(&self) -> Option<Source> {
        use Source::*;
        use TimId::*;
        let js = self.regs[JSQR];
        if self.regs[CR] & JADSTART == 0 || js & (3 << 6) == 0 {
            return None;
        }
        Some(match (js >> 2) & 15 {
            0 => Trgo(One.index()),
            1 => Cc(One.index(), 3),
            2 => Trgo(Two.index()),
            3 => Cc(Two.index(), 0),
            4 => Cc(Three.index(), 3),
            5 => Trgo(Four.index()),
            6 => Exti11,
            7 => Cc(Eight.index(), 3),
            8 => Trgo2(One.index()),
            9 => Trgo(Eight.index()),
            10 => Trgo2(Eight.index()),
            11 => Cc(Three.index(), 2),
            12 => Trgo(Three.index()),
            13 => Cc(Three.index(), 0),
            14 => Trgo(Six.index()),
            _ => Trgo(Fifteen.index()),
        })
    }
    pub(super) fn validate_injected(
        &self,
        ctx: u32,
        i: usize,
        ccr: u32,
    ) -> Result<(), &'static str> {
        for rank in 0..=ctx & 3 {
            self.validate_channel((ctx >> (8 + rank * 6)) & 31, i, ccr)?;
        }
        Ok(())
    }
    pub(super) fn jsqr_write(&mut self, ctx: u32, i: usize, ccr: u32) -> Result<(), &'static str> {
        if self.regs[CFGR] & JQDIS != 0 {
            if self.regs[CR] & JADSTART == 0 && !self.j.active {
                self.regs[JSQR] = ctx;
                self.j.rank = 0;
            }
        } else if self.j.queue.full() {
            self.regs[ISR] |= 1 << 10;
        } else {
            if ctx & (3 << 6) == 0 {
                return Err("ADC injected queue requires hardware trigger");
            }
            self.validate_injected(ctx, i, ccr)?;
            self.j.queue.push(&mut self.regs[JSQR], ctx);
        }
        Ok(())
    }
    pub(super) fn active_channel(&self) -> u32 {
        if self.j.active {
            self.regs[JSQR] >> (8 + 6 * self.j.rank) & 31
        } else {
            self.channel(self.rank)
        }
    }
    pub(super) fn inject(&mut self, now: Tick, resume: bool) {
        if self.j.active {
            return;
        }
        self.j.active = true;
        self.j.resume = resume;
        if self.regs[CFGR2] & (1 << 10 | 2) == 1 << 10 {
            self.samples = 0;
            self.sum = 0;
        }
        self.j.saved_samples = std::mem::take(&mut self.samples);
        self.j.saved_sum = std::mem::take(&mut self.sum);
        self.clock.restart();
        self.sample(now);
    }
    fn resume_regular(&mut self, now: Tick) {
        self.j.active = false;
        self.samples = std::mem::take(&mut self.j.saved_samples);
        self.sum = std::mem::take(&mut self.j.saved_sum);
        if std::mem::take(&mut self.j.resume) {
            self.continue_regular(now);
        } else {
            self.idle();
        }
    }
    pub(super) fn stop_injected(&mut self, now: Tick) {
        self.regs[CR] &= !JADSTART;
        self.j.rank = 0;
        if self.regs[CFGR] & JQDIS == 0 {
            let empty = self.regs[CFGR] & JQM != 0;
            self.j.queue.flush(&mut self.regs[JSQR], empty);
        }
        if self.j.active {
            self.resume_regular(now);
        }
    }
    pub(super) fn finish_injected(&mut self, now: Tick, data: u32) {
        self.j.last = 32 + self.j.rank as usize;
        self.regs[self.j.last] = data;
        self.regs[ISR] |= JEOC;
        let cfg = self.regs[CFGR];
        if self.j.rank == self.regs[JSQR] & 3 {
            self.j.rank = 0;
            self.regs[ISR] |= JEOS;
            if cfg & JQDIS == 0 {
                self.j.queue.complete(&mut self.regs[JSQR], cfg & JQM != 0);
            }
        } else {
            self.j.rank += 1;
            if cfg & JDISCEN == 0 {
                self.sample(now);
                return;
            }
        }
        if cfg & JQDIS != 0 && self.regs[JSQR] & (3 << 6) == 0 {
            self.regs[CR] &= !JADSTART;
        }
        if cfg & JAUTO != 0 && !self.external() && !self.j.resume {
            self.regs[CR] &= !ADSTART;
        }
        self.resume_regular(now);
    }
    pub(super) fn valid_injection(&self, i: usize) -> bool {
        let cr = self.regs[CR];
        let cfg = self.regs[CFGR];
        let active = matches!(self.phase, Phase::Sample | Phase::Convert(_));
        let ready = |ctx| {
            self.validate_injected(ctx, i, VREFEN | TSEN | VBATEN)
                .is_ok()
        };
        self.j.rank <= self.regs[JSQR] & 3
            && matches!(self.j.last, 0 | 32..=35)
            && self
                .j
                .queue
                .valid(self.regs[JSQR], cfg & JQDIS == 0, |ctx| {
                    ctx & !writable(0x4c) == 0 && ctx & (3 << 6) != 0 && ready(ctx)
                })
            && (!self.j.active
                || active
                    && ready(self.regs[JSQR])
                    && (cr & JADSTART != 0 || cfg & JAUTO != 0 && cr & ADSTART != 0))
            && (cr & JADSTART == 0
                || cr & ADEN != 0
                    && (self.j.active
                        || self.injected_source().is_some()
                        || cfg & JQDIS == 0 && self.j.queue.empty()))
            && (!self.j.resume || self.j.active && cr & ADSTART != 0)
            && self.j.saved_samples < 256
            && self.j.saved_sum <= 4095 * self.j.saved_samples
    }
}
