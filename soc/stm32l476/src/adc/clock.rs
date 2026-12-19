use crate::rcc::Rcc;
use essiun_core::time::Tick;

// Carry the excess of the rounded-up HCLK deadline across both phases and
// successive ranks. Several short phases can finish on the same HCLK tick.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Clock {
    hclk: u64,
    twice_adc: u64,
    excess: u64,
}
impl Clock {
    pub fn new(r: &Rcc, ccr: u32) -> Result<Self, &'static str> {
        let bus = u64::from(r.hclk_hz());
        let (source, div) = match (ccr >> 16) & 3 {
            1 if bus != u64::from(r.sysclk_hz()) => {
                return Err("ADC CKMODE HCLK/1 requires AHB prescaler 1");
            }
            1 => (bus, 1),
            2 => (bus, 2),
            3 => (bus, 4),
            _ => {
                let (source, den) = r.adc_source().ok_or("ADC asynchronous clock unavailable")?;
                let div = *[1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256]
                    .get((ccr >> 18 & 15) as usize)
                    .ok_or("ADC reserved PRESC")?;
                (source, den * div)
            }
        };
        if source > 80_000_000 * div {
            return Err("ADC clock exceeds 80 MHz");
        }
        Ok(Self {
            hclk: bus * div,
            twice_adc: 2 * source,
            excess: 0,
        })
    }
    pub fn restart(&mut self) {
        self.excess = 0;
    }
    pub fn after(&mut self, now: Tick, half_cycles: u64) -> Option<Tick> {
        let units = self.hclk * half_cycles;
        let ticks = units.saturating_sub(self.excess).div_ceil(self.twice_adc);
        self.excess = self.excess + ticks * self.twice_adc - units;
        now.0.checked_add(ticks).map(Tick)
    }
    pub fn valid(&self, remaining: u64, half_cycles: u64) -> bool {
        (1..=64 * 256 * 80_000_000).contains(&self.hclk)
            && (1..=2 * 8 * 344_000_000).contains(&self.twice_adc)
            && self.excess < self.twice_adc
            && remaining <= (self.hclk * half_cycles).div_ceil(self.twice_adc)
    }
}
