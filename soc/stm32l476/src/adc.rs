//! RM0351 ADC. A command latches its clock ratio. DS10198 regulator startup
//! likewise uses HCLK at ADVREGEN, without rescaling on later clock changes.
//! Host inputs represent the analog node directly, independent of GPIO ASCR.
//! An undriven node reads zero. VDDA and VBAT are both 3300 mV.
mod clock;
use crate::tim::{Tim, TimId};
use crate::{gpio::PortId, rcc::Rcc};
use clock::Clock;
use mimop_core::time::Tick;
use mimop_stm32_common::ip::{
    merge,
    tim::trgo::{Edges, Source},
};

// RM0351 §18.4.18, regular ADC1..3 trigger mux.
fn source(cfg: u32) -> Option<Source> {
    use Source::*;
    use TimId::*;
    Some(match cfg >> 6 & 15 {
        ch @ 0..=2 => Cc(One.index(), ch as usize),
        3 => Cc(Two.index(), 1),
        4 => Trgo(Three.index()),
        5 => Cc(Four.index(), 3),
        6 => Exti11,
        7 => Trgo(Eight.index()),
        9 => Trgo(One.index()),
        11 => Trgo(Two.index()),
        12 => Trgo(Four.index()),
        13 => Trgo(Six.index()),
        14 => Trgo(Fifteen.index()),
        15 => Cc(Three.index(), 3),
        _ => return None,
    })
}

const ISR: usize = 0;
const IER: usize = 1;
const CR: usize = 2;
const CFGR: usize = 3;
const CFGR2: usize = 4;
const SMPR1: usize = 5;
const AWD2CR: usize = 40;
const AWD3CR: usize = 41;
const DIFSEL: usize = 44;
const SQR1: usize = 12;
const DR: usize = 16;
const CALFACT: usize = 45;
const ADVREGEN: u32 = 1 << 28;
const DEEPPWD: u32 = 1 << 29;
const ADCALDIF: u32 = 1 << 30;
const ADCAL: u32 = 1 << 31;
const ADEN: u32 = 1;
const ADDIS: u32 = 2;
const ADSTART: u32 = 4;
const ADSTP: u32 = 16;
const ADRDY: u32 = 1;
const EOSMP: u32 = 2;
const EOC: u32 = 4;
const EOS: u32 = 8;
const OVR: u32 = 16;
const DMAEN: u32 = 1;
const DMACFG: u32 = 2;
const ALIGN: u32 = 1 << 5;
const OVRMOD: u32 = 1 << 12;
const VREFEN: u32 = 1 << 22;
const TSEN: u32 = 1 << 23;
const VBATEN: u32 = 1 << 24;
const CAL_HALF_CYCLES: u64 = 2 * 116;
const ENABLE_HALF_CYCLES: u64 = 2 * 4;
pub(crate) const TS_CAL1: u32 = 1035;
const CONT: u32 = 1 << 13;

/// One-based ADC instance and LQFP64 external channel.
pub fn pad(instance: usize, ch: u8) -> Option<(PortId, u8)> {
    use PortId::*;
    if instance > 3 || instance == 0 || instance == 3 && ch > 4 {
        return None;
    }
    Some(match ch {
        1..=4 => (C, ch - 1),
        5..=12 => (A, ch - 5),
        13..=14 => (C, ch - 9),
        15..=16 => (B, ch - 15),
        _ => return None,
    })
}

pub const fn writable(off: u32) -> u32 {
    match off {
        0 | 4 | 0x10 => 0x7ff,
        8 => 0xf000003f,
        12 => 0xffff7fff,
        0x14 => 0xbfffffff,
        0x18 => 0x07ffffff,
        0x20 => 0x0fff0fff,
        0x24 | 0x28 => 0x00ff00ff,
        0x30 => 0x1f7df7cf,
        0x34 | 0x38 => 0x1f7df7df,
        0x3c => 0x7df,
        0x4c => 0x7df7dfff,
        0x60 | 0x64 | 0x68 | 0x6c => 0xfc000fff,
        0xa0 | 0xa4 => 0x7ffff,
        0xb0 => 0xfffe,
        0xb4 => 0x7f007f,
        0x308 => 0x01ffef1f,
        _ => 0,
    }
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
enum Phase {
    Idle,
    Regulator,
    Calibration,
    Enable,
    Sample,
    Convert(u16),
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Unit {
    #[serde(with = "mimop_core::state::array")]
    regs: [u32; 46],
    phase: Phase,
    due: Option<Tick>,
    clock: Clock,
    rank: u32,
    dma_armed: bool,
}
impl Default for Unit {
    fn default() -> Self {
        let mut regs = [0; 46];
        regs[CR] = DEEPPWD;
        regs[8..11].fill(0x0fff0000);
        Self {
            regs,
            phase: Phase::Idle,
            due: None,
            clock: Clock::default(),
            rank: 0,
            dma_armed: false,
        }
    }
}
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Adc {
    suspended: Option<Tick>,
    units: [Unit; 3],
    ccr: u32,
    pub inputs: [Option<u32>; 16],
}
impl Adc {
    pub fn reset(&mut self, now: Tick) {
        *self = Self {
            suspended: Some(now),
            inputs: self.inputs,
            ..Default::default()
        };
    }
    pub fn set_clock(&mut self, enabled: bool, now: Tick) {
        if enabled {
            if let Some(start) = self.suspended.take() {
                self.freeze(now.0 - start.0);
            }
        } else {
            self.suspended.get_or_insert(now);
        }
    }
    pub fn next_event(&self) -> Option<Tick> {
        if self.suspended.is_some() {
            return None;
        }
        self.units.iter().filter_map(|u| u.due).min()
    }
    // Stop and AHB clock gating suspend the entire pipeline, including startup.
    pub fn freeze(&mut self, delta: u64) {
        for u in &mut self.units {
            if let Some(t) = &mut u.due {
                t.0 = t.0.saturating_add(delta);
            }
        }
    }
    pub fn irq(&self, i: usize) -> bool {
        let r = &self.units[i].regs;
        r[ISR] & r[IER] != 0
    }
    pub fn request(&self, i: usize) -> bool {
        let u = &self.units[i];
        u.dma_armed && u.regs[CFGR] & DMAEN != 0 && u.regs[ISR] & EOC != 0
    }
    pub fn dma_done(&mut self, i: usize) {
        let u = &mut self.units[i];
        if u.regs[CFGR] & DMACFG == 0 {
            u.dma_armed = false;
        }
    }
    pub fn peek(&self, off: u32) -> u32 {
        match off {
            0x300 => self.units[0].regs[ISR] | self.units[1].regs[ISR] << 16,
            0x308 => self.ccr,
            0x30c => self.units[0].regs[DR] | self.units[1].regs[DR] << 16,
            0..0x300 => self.units[(off >> 8) as usize]
                .regs
                .get((off as usize & 255) / 4)
                .copied()
                .unwrap_or(0),
            _ => 0,
        }
    }
    pub fn read(&mut self, off: u32) -> u32 {
        if off < 0x300 && off & 255 == 0x40 {
            self.units[(off >> 8) as usize].regs[ISR] &= !EOC;
        }
        self.peek(off)
    }
    pub fn write(
        &mut self,
        off: u32,
        v: u32,
        lanes: u32,
        now: Tick,
        r: &Rcc,
    ) -> Result<(), &'static str> {
        if off >= 0x300 {
            self.ccr = merge(self.ccr, v, lanes, writable(off));
            return Ok(());
        }
        let i = (off >> 8) as usize;
        let u = &mut self.units[i];
        let off = off & 255;
        let index = off as usize / 4;
        let Some(&old) = u.regs.get(index) else {
            return Ok(());
        };
        let value = merge(old, v, lanes, writable(off));
        match index {
            ISR => u.regs[ISR] &= !(v & lanes),
            CR => u.control(value, now, r, self.ccr, i)?,
            19 if value & (3 << 6) != 0 => return Err("unsupported: ADC injected JEXTEN"),
            CALFACT if u.regs[CR] & (ADEN | ADSTART) != ADEN => {}
            // The active regular sequence must remain the one validated at ADSTART.
            3..=6 | 12..=15 | 40 | 41 | 44 if u.regs[CR] & ADSTART != 0 => {}
            _ => u.regs[index] = value,
        }
        Ok(())
    }
    fn sources(&self) -> impl Iterator<Item = Source> + '_ {
        self.units
            .iter()
            .filter(|u| self.suspended.is_none() && u.external())
            .filter_map(|u| source(u.regs[CFGR]))
    }
    pub(crate) fn watches(&self, i: usize) -> bool {
        self.sources()
            .any(|s| s.timer().is_some_and(|(t, _)| t == i))
    }
    pub(crate) fn trigger_deadline(&self, timers: &[Tim]) -> Option<Tick> {
        self.sources()
            .filter_map(Source::timer)
            .filter_map(|(i, ch)| timers[i].trigger_deadline(ch))
            .min()
    }
    pub(crate) fn timer_edges(&mut self, i: usize, e: Edges, now: Tick) {
        self.trigger(now, |s| s.edges(i, e));
    }
    pub(crate) fn trigger(&mut self, now: Tick, edges: impl Fn(Source) -> u32) {
        if self.suspended.is_some() {
            return;
        }
        for u in &mut self.units {
            if u.phase == Phase::Idle
                && u.external()
                && let Some(s) = source(u.regs[CFGR])
                && edges(s) & (u.regs[CFGR] >> 10) != 0
            {
                u.rank = 0;
                u.clock.restart();
                u.sample(now);
            }
        }
    }
    pub fn sync(&mut self, now: Tick) {
        for u in &mut self.units {
            while u.due == Some(now) {
                u.advance(now, &self.inputs);
            }
        }
    }
    pub fn valid(&self, now: Tick, enabled: bool) -> bool {
        let at = self.suspended.unwrap_or(now);
        self.suspended.is_none() == enabled
            && at <= now
            && self.inputs.iter().flatten().all(|&mv| mv <= 3300)
            && self.ccr & !writable(0x308) == 0
            && self.units.iter().enumerate().all(|(i, u)| u.valid(at, i))
    }
}
impl Unit {
    fn external(&self) -> bool {
        self.regs[CR] & ADSTART != 0 && self.regs[CFGR] & (3 << 10) != 0
    }
    fn channel(&self, rank: u32) -> u32 {
        let slot = rank + 1;
        self.regs[SQR1 + (slot / 5) as usize] >> (slot % 5 * 6) & 31
    }
    fn validate_sequence(&self, i: usize, ccr: u32) -> Result<(), &'static str> {
        let cfg = self.regs[CFGR];
        if i != 2 && ccr & 31 != 0 {
            return Err("unsupported ADC dual mode");
        }
        if cfg & (3 << 10) != 0 && source(cfg).is_none() {
            return Err("unsupported: ADC TRGO2 trigger");
        }
        if cfg & (1 << 14) != 0 {
            return Err("unsupported ADC AUTDLY");
        }
        if cfg & (1 << 16) != 0 {
            return Err("unsupported ADC discontinuous mode");
        }
        if cfg & (1 << 25) != 0 {
            return Err("unsupported ADC automatic injected group");
        }
        if self.regs[CFGR2] & 3 != 0 {
            return Err("unsupported ADC oversampling");
        }
        if cfg & (3 << 23) != 0 || self.regs[AWD2CR] | self.regs[AWD3CR] != 0 {
            return Err("unsupported ADC analog watchdog");
        }
        for rank in 0..=self.regs[SQR1] & 15 {
            let ch = self.channel(rank);
            if self.regs[DIFSEL] & (1 << ch) != 0 {
                return Err("unsupported ADC differential input");
            }
            match ch {
                0 if i == 0 && ccr & VREFEN != 0 => {}
                17 | 18 if i == 1 => return Err("unsupported ADC2 DAC output"),
                17 if ccr & TSEN != 0 => {}
                18 if ccr & VBATEN != 0 => {}
                0 | 17 | 18 => return Err("ADC internal channel unavailable or disabled"),
                _ if pad(i + 1, ch as u8).is_some() => {}
                _ => return Err("unsupported ADC unbonded channel"),
            }
        }
        Ok(())
    }
    fn control(
        &mut self,
        v: u32,
        now: Tick,
        r: &Rcc,
        ccr: u32,
        i: usize,
    ) -> Result<(), &'static str> {
        let old = self.regs[CR];
        if v & 8 != 0 {
            return Err("unsupported ADC injected group");
        }
        if v & DEEPPWD != 0 && v & ADVREGEN != 0 {
            return Err("ADC ADVREGEN requires DEEPPWD cleared");
        }
        if v & (ADCAL | ADEN | ADSTART) != 0
            && (old & ADVREGEN == 0 || self.phase == Phase::Regulator)
        {
            return Err("ADC regulator not ready before ADCAL/ADEN");
        }
        if v & ADVREGEN == 0 {
            self.idle();
            self.regs[CR] = v & (DEEPPWD | ADCALDIF);
            if v & DEEPPWD != 0 {
                self.regs[CALFACT] = 0;
            }
            return Ok(());
        }
        if old & ADVREGEN == 0 {
            self.phase = Phase::Regulator;
            self.due = now
                .0
                .checked_add((r.hclk_hz() as u64).div_ceil(50_000))
                .map(Tick);
        }
        if v & ADSTP != 0 && old & ADSTART != 0 {
            self.idle();
            self.regs[CR] &= !ADSTART;
        }
        if v & ADDIS != 0 && self.regs[CR] & ADSTART == 0 && old & ADEN != 0 {
            self.idle();
            self.regs[CR] &= !ADEN;
            return Ok(());
        }
        if self.phase == Phase::Calibration || old & ADSTART != 0 {
            return Ok(());
        }
        if v & ADCAL != 0 {
            if (v | old) & ADEN != 0 {
                return Err("ADCAL requires ADEN cleared");
            }
            self.clock = Clock::new(r, ccr)?;
            self.schedule(now, Phase::Calibration, CAL_HALF_CYCLES);
        } else if v & ADSTART != 0 {
            if old & ADEN == 0 || self.phase == Phase::Enable {
                return Err("ADSTART before ADC ready");
            }
            self.validate_sequence(i, ccr)?;
            self.clock = Clock::new(r, ccr)?;
            self.rank = 0;
            self.dma_armed = self.regs[CFGR] & DMAEN != 0;
            if self.regs[CFGR] & (3 << 10) == 0 {
                self.sample(now);
            }
        } else if v & ADEN != 0 && old & ADEN == 0 {
            self.clock = Clock::new(r, ccr)?;
            // Nominal ADRDY latency of four ADC clocks.
            self.schedule(now, Phase::Enable, ENABLE_HALF_CYCLES);
        }
        self.regs[CR] = (v & (ADCALDIF | ADCAL | ADVREGEN | ADEN | ADSTART)) | (old & ADEN);
        Ok(())
    }
    fn idle(&mut self) {
        self.phase = Phase::Idle;
        self.due = None;
    }
    fn schedule(&mut self, now: Tick, phase: Phase, half_cycles: u64) {
        self.phase = phase;
        self.due = self.clock.after(now, half_cycles);
    }
    fn sample(&mut self, now: Tick) {
        let ch = self.channel(self.rank);
        let smp = self.regs[SMPR1 + (ch / 10) as usize] >> (3 * (ch % 10)) & 7;
        self.schedule(
            now,
            Phase::Sample,
            [5, 13, 25, 49, 95, 185, 495, 1281][smp as usize],
        );
    }
    fn advance(&mut self, now: Tick, inputs: &[Option<u32>; 16]) {
        let cfg = self.regs[CFGR];
        let truncate = (cfg >> 3 & 3) * 2;
        match self.phase {
            Phase::Regulator => {}
            Phase::Calibration => {
                // Midscale trim in either seven-bit bank represents nominal silicon.
                let shift = if self.regs[CR] & ADCALDIF != 0 { 16 } else { 0 };
                self.regs[CALFACT] = merge(self.regs[CALFACT], 64 << shift, !0, 127 << shift);
                self.regs[CR] &= !ADCAL;
            }
            Phase::Enable => self.regs[ISR] |= ADRDY,
            Phase::Sample => {
                let ch = self.channel(self.rank);
                // At 30 C the sensor produces TS_CAL1 codes at the 3 V factory reference.
                let code = match ch {
                    17 => (TS_CAL1 * 3000 + 1650) / 3300,
                    _ => {
                        let mv = match ch {
                            0 => 1212,
                            18 => 1100,
                            _ => inputs[ch as usize - 1].unwrap_or(0),
                        };
                        (mv * 4095 + 1650) / 3300
                    }
                };
                self.regs[ISR] |= EOSMP;
                self.schedule(now, Phase::Convert(code as u16), 25 - 2 * truncate as u64);
                return;
            }
            Phase::Convert(code) => {
                let overrun = self.regs[ISR] & EOC != 0;
                if overrun {
                    self.regs[ISR] |= OVR;
                }
                if !overrun || cfg & OVRMOD != 0 {
                    let data = u32::from(code) >> truncate;
                    self.regs[DR] = if cfg & ALIGN != 0 {
                        data << (4 + truncate)
                    } else {
                        data
                    };
                }
                self.regs[ISR] |= EOC;
                if self.rank == self.regs[SQR1] & 15 {
                    self.regs[ISR] |= EOS;
                    if cfg & CONT == 0 {
                        if !self.external() {
                            self.regs[CR] &= !ADSTART;
                        }
                        self.idle();
                        return;
                    }
                    self.rank = 0;
                } else {
                    self.rank += 1;
                }
                self.sample(now);
                return;
            }
            Phase::Idle => unreachable!(),
        }
        self.idle();
    }
    fn valid(&self, now: Tick, i: usize) -> bool {
        let cr = self.regs[CR];
        let remaining = self.due.map_or(0, |t| t.0.saturating_sub(now.0));
        self.regs.iter().enumerate().all(|(n, &v)| {
            let mask = match n {
                DR => 65535,
                9 | 10 => 0x0fff00ff,
                _ => writable(n as u32 * 4),
            };
            v & !mask == 0
        }) && self.due.is_some() == (self.phase != Phase::Idle)
            && self.due.is_none_or(|t| t > now)
            && (cr & ADCAL != 0) == (self.phase == Phase::Calibration)
            && (cr & ADSTART != 0)
                == (matches!(self.phase, Phase::Sample | Phase::Convert(_))
                    || self.phase == Phase::Idle && self.external())
            && cr & !(ADCAL | ADCALDIF | DEEPPWD | ADVREGEN | ADEN | ADSTART) == 0
            && (cr & DEEPPWD == 0 || cr & ADVREGEN == 0)
            && ((self.phase == Phase::Idle && cr & ADEN == 0) || cr & ADVREGEN != 0)
            && self.rank < 16
            && match self.phase {
                Phase::Idle if self.external() => {
                    cr & ADEN != 0
                        && self.clock.valid(0, 0)
                        && self.validate_sequence(i, VREFEN | TSEN | VBATEN).is_ok()
                }
                Phase::Idle => true,
                Phase::Regulator => remaining <= 1600 && cr & ADEN == 0,
                Phase::Calibration => {
                    self.clock.valid(remaining, CAL_HALF_CYCLES) && cr & ADEN == 0
                }
                Phase::Enable => self.clock.valid(remaining, ENABLE_HALF_CYCLES) && cr & ADEN != 0,
                Phase::Sample | Phase::Convert(_) => {
                    self.clock.valid(
                        remaining,
                        if self.phase == Phase::Sample {
                            1281
                        } else {
                            25
                        },
                    ) && cr & ADEN != 0
                        && self.rank <= self.regs[SQR1] & 15
                        && self.validate_sequence(i, VREFEN | TSEN | VBATEN).is_ok()
                        && !matches!(self.phase, Phase::Convert(4096..))
                }
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn suspension_must_match_clock_and_time() {
        let mut adc = Adc::default();
        adc.set_clock(false, Tick(5));
        assert!(!adc.valid(Tick(4), false));
        assert!(!adc.valid(Tick(5), true));
        assert!(adc.valid(Tick(5), false));
    }

    #[test]
    fn impossible_deadlines_and_power_states_are_rejected() {
        let mut adc = Adc::default();
        adc.units[0].phase = Phase::Regulator;
        adc.units[0].regs[CR] = ADVREGEN;
        adc.units[0].due = Some(Tick(80));
        assert!(adc.valid(Tick(0), true));
        assert!(!adc.valid(Tick(80), true));
        adc.units[0].due = Some(Tick(u64::MAX));
        assert!(!adc.valid(Tick(0), true));
        adc.units[0].due = Some(Tick(80));
        adc.units[0].regs[CR] |= DEEPPWD;
        assert!(!adc.valid(Tick(0), true));
    }
}
