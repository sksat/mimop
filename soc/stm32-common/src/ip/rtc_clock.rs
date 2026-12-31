//! Preserve fractional oscillator cycles when HCLK or the RTC source changes.
use mimop::time::Tick;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Clock {
    at: u64,
    phase: u64,
    denominator: u64,
    hz: u32,
    #[serde(skip)]
    pub next: Option<Tick>,
}

impl Clock {
    pub fn valid(&self, now: Tick) -> bool {
        self.at <= now.0
            && self.phase < self.denominator.max(1)
            && (self.hz == 0 || self.denominator != 0)
    }
    pub fn bind(&mut self, hz: u32, hclk: u32, divisor: u32) {
        let den = u64::from(hclk.max(1)) * u64::from(divisor.max(1));
        if self.denominator != den {
            self.phase = (u128::from(self.phase) * u128::from(den)
                / u128::from(self.denominator.max(1))) as u64;
            self.denominator = den;
        }
        self.hz = hz;
    }
    pub fn elapsed(&mut self, now: Tick) -> u64 {
        let delta = now.0.saturating_sub(self.at);
        self.at = now.0;
        if self.hz == 0 || delta == 0 {
            return 0;
        }
        let total = u128::from(delta) * u128::from(self.hz) + u128::from(self.phase);
        self.phase = (total % u128::from(self.denominator)) as u64;
        (total / u128::from(self.denominator)) as u64
    }
    pub fn schedule(&mut self, cycles: Option<u64>) {
        self.next = cycles.filter(|_| self.hz != 0).and_then(|n| {
            let ticks = (u128::from(n) * u128::from(self.denominator) - u128::from(self.phase))
                .div_ceil(u128::from(self.hz));
            self.at.checked_add(u64::try_from(ticks).ok()?).map(Tick)
        });
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Domain {
    pub clock: Clock,
    pub rtc: super::rtc_v2::Rtc,
}

impl Domain {
    pub fn advance(&mut self, now: Tick, shadow: bool) {
        let cycles = self.clock.elapsed(now);
        if cycles != 0 {
            self.rtc.advance_clock(cycles, shadow);
        }
    }
    pub fn schedule(&mut self, shadow: bool) {
        if self.clock.hz == 0 {
            self.clock.next = None;
        } else {
            self.clock.schedule(self.rtc.next_cycles(shadow));
        }
    }
    pub fn lines(&self, alarm: u32, tamper: u32, wake: u32) -> u32 {
        let [a, t, w] = self.rtc.interrupts();
        (u32::from(a) << alarm) | (u32::from(t) << tamper) | (u32::from(w) << wake)
    }
    pub fn access(
        &mut self,
        caps: super::rtc_v2::Capabilities,
        off: u32,
        lanes: u32,
        write: Option<u32>,
    ) -> Result<u32, &'static str> {
        if !caps.implemented(off) {
            return Err("RTC reserved register");
        }
        if lanes != u32::MAX && !(off == super::rtc_v2::WPR && lanes == 255) {
            return Err("RTC requires word access");
        }
        if let Some(value) = write {
            self.rtc.write(caps, off, value)?;
            Ok(0)
        } else {
            Ok(self.rtc.read(off))
        }
    }
}
