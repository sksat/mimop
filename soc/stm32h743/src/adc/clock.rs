use super::*;
impl Common {
    // Revision V divides by two, so one source period buys one half-cycle.
    pub(super) fn rate(&self) -> Result<Ratio, &'static str> {
        let mode = field(self.ccr, CKMODE);
        let (source, div) = if mode == 0 {
            let div = [1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256]
                .get(field(self.ccr, PRESC) as usize)
                .copied()
                .ok_or("reserved ADC PRESC")?;
            (self.clocks.kernel, div)
        } else {
            (self.clocks.sclk, 1 << (mode - 1))
        };
        let (n, d) = source
            .filter(|&(n, d)| n > 0 && d > 0 && self.clocks.bus)
            .ok_or("ADC clock stopped")?;
        Ok((n.saturating_mul(div), d))
    }
}
impl Unit {
    pub(super) fn begin(&mut self, phase: Phase, remaining: u32) {
        self.phase = phase;
        self.remaining = remaining;
        self.credit = (0, 1);
    }
    fn rate(&self, c: &Common, hz: u32) -> Option<Ratio> {
        match self.phase {
            Phase::Idle => None,
            Phase::Ldo => (c.clocks.bus && hz != 0).then_some((hz.into(), 100_000)),
            _ => c.rate().ok(),
        }
    }
    fn due(&self, c: &Common, hz: u32) -> Option<u64> {
        let (n, d) = self.rate(c, hz)?;
        let (a, b) = self.credit;
        let left = self.remaining as u128 * n as u128 - a as u128 * n as u128 / b as u128;
        left.div_ceil(d.into()).try_into().ok()
    }
    fn finish(&mut self, i: usize, inputs: &Inputs) {
        match self.phase {
            Phase::Ldo => self.r[ISR] |= LDORDY,
            Phase::Enable => self.r[ISR] |= ADRDY,
            Phase::Calibration => {
                let cr = self.r[CR];
                self.r[CR] &= !ADCAL;
                let factor = if cr & ADCALDIF != 0 {
                    CALFACT_D
                } else {
                    CALFACT_S
                };
                self.r[CALFACT] = (self.r[CALFACT] & !factor) | 512 << factor.trailing_zeros();
                if cr & ADCALLIN != 0 {
                    self.r[CR] |= LINCALRDYW;
                    self.linear = LINEAR;
                }
            }
            Phase::Idle => {}
            _ => return self.conversion(i, inputs),
        }
        self.begin(Phase::Idle, 0);
    }
    fn advance(
        &mut self,
        c: &Common,
        hz: u32,
        ticks: u64,
        i: usize,
        inputs: &Inputs,
        mut dfsdm: Option<&mut mimop_stm32_common::ip::dfsdm::Dfsdm>,
    ) {
        let Some((n, d)) = self.rate(c, hz) else {
            return;
        };
        let work = ticks as u128 * d as u128;
        let mut whole = work / n as u128;
        let rest = (work % n as u128) as u64;
        let (a, b) = self.credit;
        // Combine fractional progress only at clock boundaries. Bound storage if a
        // succession of unrelated denominators exceeds a 64-bit common denominator.
        let mut x = n;
        let mut y = b;
        while y != 0 {
            (x, y) = (y, x % y)
        }
        let (mut num, den) = if let Some(lcm) = (n / x).checked_mul(b) {
            (
                a as u128 * (n / x) as u128 + rest as u128 * (b / x) as u128,
                lcm,
            )
        } else {
            (a as u128 * n as u128 / b as u128 + rest as u128, n)
        };
        whole += num / den as u128;
        num %= den as u128;
        let mut boundary: Option<(Self, u128)> = None;
        while whole >= self.remaining as u128 {
            whole -= self.remaining as u128;
            self.finish(i, inputs);
            if self.r[CFGR] & DMNGT == DFSDM
                && self.r[ISR] & EOC != 0
                && let Some(f) = dfsdm.as_deref_mut()
                && f.adc(i, self.scan.fifo[0].0 as i16)
            {
                self.take_head();
            }
            // Inputs and clocks are constant throughout a sync. Once even the FIFO
            // and sticky flags repeat, whole scans have no observable side effects.
            if whole > 65536 && dfsdm.is_none() && self.sequence_boundary() {
                if let Some((previous, at)) = &boundary
                    && previous == self
                {
                    whole %= at - whole;
                } else {
                    boundary = Some((self.clone(), whole))
                }
            }
            if self.phase == Phase::Idle {
                return;
            }
        }
        self.remaining -= whole as u32;
        self.credit = (num as u64, den);
    }
}
impl Adc {
    pub fn next_event(&self) -> Option<Tick> {
        self.units
            .iter()
            .enumerate()
            .filter_map(|(i, u)| u.due(&self.common[i / 2], self.hz))
            .min()
            .and_then(|t| self.now.checked_add(t))
            .map(Tick)
            .into_iter()
            .chain(self.inputs.vref.deadline())
            .min()
    }
    pub fn sync(&mut self, now: Tick) {
        if now.0 <= self.now {
            return;
        }
        if let Some(due) = self.inputs.vref.deadline().filter(|due| *due <= now) {
            if due.0 > self.now + 1 {
                self.sync(Tick(due.0 - 1));
            }
            self.inputs.vref.sync(now, inputs::scale);
        }
        for (i, u) in self.units.iter_mut().enumerate() {
            u.advance(
                &self.common[i / 2],
                self.hz,
                now.0 - self.now,
                i,
                &self.inputs,
                (self.dfsdm_enabled && u.r[CFGR] & DMNGT == DFSDM).then_some(self.dfsdm.as_mut()),
            );
        }
        self.now = now.0;
    }
}
