//! STM32G0 ADC register and conversion engine (RM0444 §15).
use crate::tim::TimId;
use mimop_stm32_common::ip::{merge, tim::trgo::Source};

// RM0444 §15, CFGR1.EXTSEL (TIM4 is absent on G071).
fn source(cfg: u32) -> Result<Source, &'static str> {
    use Source::*;
    use TimId::*;
    Ok(match cfg >> 6 & 7 {
        0 => return Err("unsupported: ADC TIM1 TRGO2"),
        1 => Cc(One.index(), 3),
        2 => Trgo(Two.index()),
        3 => Trgo(Three.index()),
        4 => Trgo(Fifteen.index()),
        5 => Trgo(Six.index()),
        6 => return Err("unsupported: ADC reserved TIM4 trigger"),
        _ => Exti11,
    })
}

const ISR: usize = 0;
const IER: usize = 1;
const CR: usize = 2;
const CFGR1: usize = 3;
const CFGR2: usize = 4;
const SMPR: usize = 5;
const CHSELR: usize = 10;
const DR: usize = 16;
const CCR: usize = 0x308 / 4;
const CONT: u32 = 1 << 13;
const WAIT: u32 = 1 << 14;
const AUTOFF: u32 = 1 << 15;
const DISCEN: u32 = 1 << 16;
const ADEN: u32 = 1;
const ADSTART: u32 = 4;
const ADVREGEN: u32 = 1 << 28;
const ADCAL: u32 = 1 << 31;
const EOC: u32 = 1 << 2;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Adc {
    #[serde(with = "mimop::state::array")]
    regs: [u32; CCR + 1],
    voltages: [Option<u32>; 19],
    regulator_ready: u64,
    ready_due: Option<u64>,
    due: Option<u64>,
    sample_due: Option<u64>,
    sequence: [u8; 19],
    sequence_len: usize,
    position: usize,
    dma_pending: bool,
    dma_armed: bool,
    dma_final_pending: bool,
    tovs_waiting: bool,
    tovs_remaining: u32,
    tovs_sum: u32,
    #[serde(skip)]
    halted: Option<&'static str>,
}
impl Default for Adc {
    fn default() -> Self {
        Self::new()
    }
}
impl Adc {
    pub(crate) fn freeze(&mut self, dt: u64) {
        for t in [&mut self.ready_due, &mut self.due, &mut self.sample_due]
            .into_iter()
            .flatten()
        {
            *t = t.saturating_add(dt);
        }
    }
    pub fn valid_saved_state(&self) -> bool {
        self.sequence_len <= self.sequence.len()
            && (self.sequence_len == 0 && self.position < self.sequence.len()
                || self.sequence_len != 0 && self.position < self.sequence_len)
            && self.sequence[..self.sequence_len]
                .iter()
                .all(|&channel| channel < 19)
            && self.voltages.iter().flatten().all(|&mv| mv <= 3300)
    }
    pub const fn writable_mask(off: u32, sequence_mode: bool) -> u32 {
        match off {
            0 | 4 => 0x2b9f,
            8 => 0x9000_0017,
            0xc => 0x7ce1_fdff,
            0x10 => 0xe000_03fd,
            0x14 => 0x07ff_ff77,
            0x20 | 0x24 | 0x2c => 0x0fff_0fff,
            0x28 => {
                if sequence_mode {
                    u32::MAX
                } else {
                    0x7ffff
                }
            }
            0xa0 | 0xa4 => 0x7ffff,
            0xb4 => 0x7f,
            0x308 => 0x01fc_0000,
            _ => 0,
        }
    }
    pub fn new() -> Self {
        let mut regs = [0; CCR + 1];
        regs[0x20 / 4] = 0x0fff_0000;
        regs[0x24 / 4] = 0x0fff_0000;
        regs[0x2c / 4] = 0x0fff_0000;
        Self {
            regs,
            voltages: [None; 19],
            regulator_ready: 0,
            ready_due: None,
            due: None,
            sample_due: None,
            sequence: [0; 19],
            sequence_len: 0,
            position: 0,
            dma_pending: false,
            dma_armed: false,
            dma_final_pending: false,
            tovs_waiting: false,
            tovs_remaining: 0,
            tovs_sum: 0,
            halted: None,
        }
    }
    pub fn set_voltage(&mut self, channel: u8, mv: Option<u32>) {
        if let Some(slot) = self.voltages.get_mut(channel as usize) {
            *slot = mv;
        }
    }
    pub fn external_voltage(&self, channel: u8) -> Option<u32> {
        self.voltages.get(channel as usize).copied().flatten()
    }
    pub fn inherit_voltages(&mut self, old: &Self) {
        self.voltages = old.voltages;
    }
    pub fn read(
        &mut self,
        off: u32,
        now: u64,
        hclk: u32,
        pclk: u32,
        sysclk: u32,
        adcsel: u32,
    ) -> u32 {
        let value = self.peek(off);
        if off == 0x40 {
            // A WAIT pause within a sequence resumes on DR. Between external
            // triggers the ADC remains armed but a read must not start it.
            let resume = self.trigger().is_none()
                || (self.regs[ISR] & EOC != 0
                    && !self.tovs_waiting
                    && self.regs[CFGR1] & DISCEN == 0
                    && (self.position != 0 || self.regs[CFGR1] & CONT != 0));
            self.regs[ISR] &= !EOC;
            self.dma_pending = false;
            if self.dma_final_pending && self.regs[CFGR1] & 2 == 0 {
                self.dma_armed = false;
            }
            self.dma_final_pending = false;
            if resume
                && self.regs[CFGR1] & WAIT != 0
                && self.regs[CR] & ADSTART != 0
                && self.due.is_none()
            {
                self.schedule(now, hclk, pclk, sysclk, adcsel);
            }
        }
        value
    }
    pub fn peek(&self, off: u32) -> u32 {
        self.regs.get((off / 4) as usize).copied().unwrap_or(0)
    }
    pub fn irq(&self) -> bool {
        self.regs[ISR] & self.regs[IER] != 0
    }
    pub fn dma_request(&self) -> bool {
        self.dma_pending && self.dma_armed && self.regs[CFGR1] & 1 != 0
    }
    pub fn next_event(&self) -> Option<u64> {
        self.due
            .into_iter()
            .chain(self.sample_due)
            .chain(self.ready_due)
            .min()
    }
    pub fn unsupported(&self) -> Option<&'static str> {
        self.halted
    }
    pub fn write(
        &mut self,
        off: u32,
        value: u32,
        lanes: u32,
        now: u64,
        hclk: u32,
        pclk: u32,
        sysclk: u32,
        adcsel: u32,
    ) {
        let i = (off / 4) as usize;
        if i >= self.regs.len() {
            return;
        }
        if off == 0 {
            self.regs[ISR] &= !(value & lanes & Self::writable_mask(0, false));
            return;
        }
        let mask = Self::writable_mask(off, self.regs[CFGR1] & (1 << 21) != 0);
        if off == 8 {
            let command = value & lanes;
            if command & ADVREGEN != 0 && self.regs[CR] & ADVREGEN == 0 {
                self.regulator_ready = now + u64::from(hclk / 50_000);
            }
            if self.regs[CR] & ADEN == 0 {
                self.regs[CR] = merge(self.regs[CR], value, lanes, ADVREGEN);
            }
            if command & ADCAL != 0 {
                if self.regs[CR] & (ADEN | ADVREGEN) != ADVREGEN || now < self.regulator_ready {
                    self.halted = Some("ADC calibration precondition");
                    return;
                }
                self.regs[CR] |= ADCAL;
                self.due = self
                    .cycles_to_ticks(82 * 2, hclk, pclk, sysclk, adcsel)
                    .map(|n| now + n);
            } else if command & 2 != 0 {
                if self.regs[CR] & ADSTART != 0 {
                    return;
                }
                self.regs[CR] &= !(ADEN | ADSTART);
                self.regs[ISR] &= !1;
                self.ready_due = None;
                self.due = None;
                self.sample_due = None;
                self.dma_armed = false;
                self.tovs_waiting = false;
                self.tovs_remaining = 0;
            } else if command & 16 != 0 {
                self.regs[CR] &= !ADSTART;
                self.due = None;
                self.sample_due = None;
                self.tovs_waiting = false;
            } else {
                if command & ADEN != 0 && self.regs[CR] & ADEN == 0 {
                    if self.regs[CR] & ADVREGEN == 0 || now < self.regulator_ready {
                        self.halted = Some("ADC regulator startup");
                        return;
                    }
                    self.regs[CR] |= ADEN;
                    self.ready_due = self
                        .cycles_to_ticks(2, hclk, pclk, sysclk, adcsel)
                        .map(|n| now + n);
                }
                if command & ADSTART != 0
                    && self.regs[CR] & ADEN != 0
                    && self.regs[CR] & ADSTART == 0
                {
                    // DMA one-shot is rearmed by ADSTART, not by each hardware edge.
                    self.dma_armed = true;
                    self.dma_final_pending = false;
                    if self.regs[CFGR1] & (3 << 10) != 0 {
                        self.regs[CR] |= ADSTART;
                        return;
                    }
                    self.start(now, hclk, pclk, sysclk, adcsel);
                }
            }
            return;
        }
        if matches!(off, 0xc | 0x10 | 0x14 | 0x28 | 0x308) && self.regs[CR] & ADSTART != 0 {
            return;
        }
        if matches!(off, 0x10 | 0x308) && self.regs[CR] & ADEN != 0 {
            return;
        }
        if off == 0xb4 && self.regs[CR] & ADEN != 0 {
            return;
        }
        if off == 0xc && self.regs[CR] & ADEN != 0 {
            let allowed = 0x3 | (7 << 6) | (3 << 10);
            self.regs[i] = merge(self.regs[i], value, lanes, mask & allowed);
        } else {
            self.regs[i] = merge(self.regs[i], value, lanes, mask);
        }
        if off == 0x28 {
            self.regs[ISR] |= 1 << 13;
            self.position = 0;
        }
        if off == 0xc && self.regs[CFGR1] & ((1 << 22) | (1 << 23)) != 0 {
            self.halted = Some("ADC watchdog");
        }
        if off == 0xc
            && self.regs[CFGR1] & (3 << 10) != 0
            && let Err(reason) = source(self.regs[CFGR1])
        {
            self.halted = Some(reason);
        }
        if off == 0xc && self.regs[CFGR1] & (DISCEN | CONT) == (DISCEN | CONT) {
            self.halted = Some("ADC DISCEN with CONT");
        }
        if off == 0x10 && self.regs[CFGR2] & (1 << 29) != 0 {
            self.halted = Some("ADC LFTRIG");
        }
        if matches!(off, 0xa0 | 0xa4) && self.regs[i] != 0 {
            self.halted = Some("ADC watchdog");
        }
    }
    fn clock(&self, pclk: u32, sysclk: u32, adcsel: u32) -> Option<u32> {
        match self.regs[CFGR2] >> 30 {
            0 => {
                let src = match adcsel {
                    0 => sysclk,
                    2 => 16_000_000,
                    _ => return None,
                };
                const PRESC: [u32; 12] = [1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256];
                PRESC
                    .get(((self.regs[CCR] >> 18) & 15) as usize)
                    .map(|d| src / d)
            }
            1 => Some(pclk / 2),
            2 => Some(pclk / 4),
            _ => Some(pclk),
        }
    }
    fn cycles_to_ticks(
        &mut self,
        half_cycles: u32,
        hclk: u32,
        pclk: u32,
        sysclk: u32,
        adcsel: u32,
    ) -> Option<u64> {
        let Some(clock) = self.clock(pclk, sysclk, adcsel).filter(|v| *v != 0) else {
            self.halted = Some("ADC clock selection");
            return None;
        };
        Some(
            (u64::from(half_cycles) * u64::from(hclk))
                .div_ceil(2 * u64::from(clock))
                .max(1),
        )
    }
    pub(crate) fn trigger(&self) -> Option<Source> {
        if self.regs[CR] & ADSTART != 0 && self.regs[CFGR1] & (3 << 10) != 0 {
            source(self.regs[CFGR1]).ok()
        } else {
            None
        }
    }
    pub(crate) fn external(
        &mut self,
        edges: u32,
        now: u64,
        hclk: u32,
        pclk: u32,
        sysclk: u32,
        adcsel: u32,
    ) {
        if self.due.is_none()
            && self.ready_due.is_none()
            && edges & (self.regs[CFGR1] >> 10) != 0
            && (self.regs[CFGR1] & WAIT == 0 || self.regs[ISR] & EOC == 0)
        {
            self.start(now, hclk, pclk, sysclk, adcsel);
        }
    }
    fn start(&mut self, now: u64, hclk: u32, pclk: u32, sysclk: u32, adcsel: u32) {
        if self.tovs_waiting {
            self.tovs_waiting = false;
            self.regs[CR] |= ADSTART;
            self.schedule(now, hclk, pclk, sysclk, adcsel);
            return;
        }
        let previous_position = self.position;
        self.sequence_len = 0;
        let bitmap = self.regs[CHSELR];
        if self.regs[CFGR1] & (1 << 21) == 0 {
            for n in 0..19 {
                let ch = if self.regs[CFGR1] & 4 != 0 { 18 - n } else { n };
                if bitmap & (1 << ch) != 0 {
                    self.sequence[self.sequence_len] = ch as u8;
                    self.sequence_len += 1;
                }
            }
        } else {
            for n in 0..8 {
                let ch = ((bitmap >> (n * 4)) & 15) as u8;
                if ch == 15 {
                    break;
                }
                self.sequence[self.sequence_len] = ch;
                self.sequence_len += 1;
            }
        }
        if self.sequence_len == 0 {
            self.halted = Some("ADC empty sequence");
            return;
        }
        self.position = if self.regs[CFGR1] & DISCEN != 0 {
            previous_position.min(self.sequence_len - 1)
        } else {
            0
        };
        self.regs[CR] |= ADSTART;
        self.tovs_remaining = if self.triggered_oversampling() {
            self.ratio()
        } else {
            0
        };
        self.tovs_sum = 0;
        self.schedule(now, hclk, pclk, sysclk, adcsel);
    }
    fn schedule(&mut self, now: u64, hclk: u32, pclk: u32, sysclk: u32, adcsel: u32) {
        let ch = self.sequence[self.position];
        let smp = if self.regs[SMPR] & (1 << (8 + ch)) != 0 {
            (self.regs[SMPR] >> 4) & 7
        } else {
            self.regs[SMPR] & 7
        };
        const SAMPLE: [u32; 8] = [3, 7, 15, 25, 39, 79, 159, 321];
        let res = (self.regs[CFGR1] >> 3) & 3;
        let ratio = if self.triggered_oversampling() {
            1
        } else {
            self.ratio()
        };
        let half = (SAMPLE[smp as usize] + 25 - 4 * res) * ratio;
        self.sample_due = self
            .cycles_to_ticks(SAMPLE[smp as usize], hclk, pclk, sysclk, adcsel)
            .map(|n| now + n);
        self.due = self
            .cycles_to_ticks(half, hclk, pclk, sysclk, adcsel)
            .map(|n| now + n);
    }
    fn ratio(&self) -> u32 {
        if self.regs[CFGR2] & 1 != 0 {
            2 << ((self.regs[CFGR2] >> 2) & 7)
        } else {
            1
        }
    }
    fn triggered_oversampling(&self) -> bool {
        self.regs[CFGR2] & (1 | (1 << 9)) == (1 | (1 << 9))
    }
    pub fn sync(&mut self, now: u64, hclk: u32, pclk: u32, sysclk: u32, adcsel: u32) {
        if self.ready_due.is_some_and(|d| d <= now) {
            self.ready_due = None;
            self.regs[ISR] |= 1;
        }
        while self.due.is_some_and(|d| d <= now) {
            let due = self.due.take().unwrap();
            if self.sample_due.is_some_and(|s| s <= due) {
                self.sample_due = None;
                self.regs[ISR] |= 1 << 1;
            }
            if self.regs[CR] & ADCAL != 0 {
                self.regs[CR] &= !ADCAL;
                self.regs[ISR] |= 1 << 11;
                self.regs[0xb4 / 4] = 0x40;
                continue;
            }
            let ch = self.sequence[self.position] as usize;
            let mv = match ch {
                12 if self.regs[CCR] & (1 << 23) != 0 => 760,
                13 if self.regs[CCR] & (1 << 22) != 0 => 1212,
                14 if self.regs[CCR] & (1 << 24) != 0 => 1100,
                12..=14 => 0,
                _ => self.voltages[ch].unwrap_or(0),
            };
            let bits = 12 - 2 * ((self.regs[CFGR1] >> 3) & 3);
            let raw = ((mv.min(3300) * (1 << bits) + 1650) / 3300).min((1 << bits) - 1);
            if self.triggered_oversampling() {
                self.tovs_sum += raw;
                self.tovs_remaining -= 1;
                if self.tovs_remaining != 0 {
                    if self.trigger().is_none() {
                        self.regs[CR] &= !ADSTART;
                    }
                    self.tovs_waiting = true;
                    continue;
                }
            }
            let value = if self.regs[CFGR2] & 1 != 0 {
                let sum = if self.triggered_oversampling() {
                    self.tovs_sum
                } else {
                    raw * self.ratio()
                };
                (sum >> ((self.regs[CFGR2] >> 5) & 15)) & 0xffff
            } else {
                raw
            };
            if self.regs[ISR] & EOC != 0 {
                self.regs[ISR] |= 1 << 4;
            }
            if self.regs[ISR] & EOC == 0 || self.regs[CFGR1] & (1 << 12) != 0 {
                self.regs[DR] = (if self.regs[CFGR1] & (1 << 5) != 0 {
                    value << (16 - bits)
                } else {
                    value
                }) & 0xffff;
            }
            self.regs[ISR] |= (1 << 1) | EOC;
            self.dma_pending = self.regs[CFGR1] & 1 != 0;
            self.position += 1;
            let cfg = self.regs[CFGR1];
            let external = self.trigger().is_some();
            let end = self.position == self.sequence_len;
            let continuous = cfg & CONT != 0;
            if end {
                self.dma_final_pending = true;
                self.regs[ISR] |= 1 << 3;
                self.position = 0;
                if !external && cfg & AUTOFF != 0 {
                    self.regs[CR] &= !(ADSTART | ADEN);
                }
            }
            if self.triggered_oversampling() && (!end || continuous) {
                self.tovs_remaining = self.ratio();
                self.tovs_sum = 0;
                self.tovs_waiting = true;
            }
            // RM0444 ADC_CR: hardware triggers keep ADSTART set until ADSTP.
            if self.tovs_waiting || (end && !continuous) || cfg & DISCEN != 0 {
                if !external {
                    self.regs[CR] &= !ADSTART;
                }
                continue;
            }
            if self.regs[CR] & ADSTART != 0
                && (self.regs[CFGR1] & WAIT == 0 || self.regs[ISR] & EOC == 0)
            {
                self.schedule(due, hclk, pclk, sysclk, adcsel);
            }
        }
        if self.sample_due.is_some_and(|d| d <= now) {
            self.sample_due = None;
            self.regs[ISR] |= 1 << 1;
        }
    }
}

#[cfg(test)]
mod state_validation_tests {
    use super::*;

    #[test]
    fn malformed_sequence_cannot_be_restored() {
        let mut adc = Adc::new();
        adc.sequence_len = 20;
        assert!(!adc.valid_saved_state());
        adc.sequence_len = 1;
        adc.sequence[0] = 19;
        assert!(!adc.valid_saved_state());
        adc.sequence[0] = 0;
        adc.position = 1;
        assert!(!adc.valid_saved_state());
    }
}
