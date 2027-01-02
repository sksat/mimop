//! RM0351 ADC. A command latches its clock ratio. DS10198 regulator startup
//! likewise uses HCLK at ADVREGEN, without rescaling on later clock changes.
//! Host inputs represent the analog node directly, independent of GPIO ASCR.
//! An undriven node reads zero. VDDA and VBAT are both 3300 mV.
mod clock;
mod injected;
const JSQR: usize = 19;
const JADSTART: u32 = 8;
const JADSTP: u32 = 32;
const JEOC: u32 = 32;
const JEOS: u32 = 64;
const JAUTO: u32 = 1 << 25;
const JDISCEN: u32 = 1 << 20;
const JQM: u32 = 1 << 21;
const JQDIS: u32 = 1 << 31;
use crate::tim::{Tim, TimId};
use crate::{gpio::PortId, rcc::Rcc};
use clock::Clock;
use mimop::time::Tick;
use mimop_stm32_common::ip::opamp::{OpAmp, open_loop};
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
        8 => Trgo2(Eight.index()),
        9 => Trgo(One.index()),
        10 => Trgo2(One.index()),
        11 => Trgo(Two.index()),
        12 => Trgo(Four.index()),
        13 => Trgo(Six.index()),
        14 => Trgo(Fifteen.index()),
        _ => Cc(Three.index(), 3),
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
const AUTDLY: u32 = 1 << 14;
const DISCEN: u32 = 1 << 16;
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
    WaitRead,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Unit {
    slave_delay: u64,
    #[serde(with = "mimop::state::array")]
    regs: [u32; 46],
    phase: Phase,
    due: Option<Tick>,
    clock: Clock,
    j: injected::Injection,
    rank: u32,
    sum: u32,
    samples: u32,
    dma_armed: bool,
    awd_out: u8,
}
impl Default for Unit {
    fn default() -> Self {
        let mut regs = [0; 46];
        regs[CR] = DEEPPWD;
        regs[CFGR] = JQDIS;
        regs[8..11].fill(0x0fff0000);
        Self {
            regs,
            slave_delay: 0,
            phase: Phase::Idle,
            due: None,
            clock: Clock::default(),
            j: Default::default(),
            rank: 0,
            sum: 0,
            samples: 0,
            dma_armed: false,
            awd_out: 0,
        }
    }
}
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Adc {
    suspended: Option<Tick>,
    units: [Unit; 3],
    ccr: u32,
    alternate_slave: bool,
    pub internal: mimop_stm32_common::ip::adc::Internal,
    pub opamp: [OpAmp; 2],
    dac: [Option<u32>; 4],
    pub inputs: [Option<u32>; 16],
}
mod opamp {
    pub const CALON: u32 = 1 << 12;
    pub const CALSEL: u32 = 1 << 13;
    pub const USERTRIM: u32 = 1 << 14;
    pub const CALOUT: u32 = 1 << 15;
    pub const RANGE: u32 = 1 << 31;
    pub const MASK: [u32; 2] = [0x8000_773f, 0x773f];
}
impl Adc {
    pub fn reset(&mut self, now: Tick) {
        *self = Self {
            suspended: Some(now),
            internal: self.internal,
            opamp: self.opamp.clone(),
            dac: self.dac,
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
    /// ADCy_AWDx_OUT (RM0351 §18.4.29), three bits for each ADC.
    pub(crate) fn watchdog_outputs(&self) -> u32 {
        self.units.iter().rev().fold(0, |word, u| {
            let enabled = u32::from(u.regs[CFGR] & 3 << 23 != 0)
                | u32::from(u.regs[AWD2CR] != 0) << 1
                | u32::from(u.regs[AWD3CR] != 0) << 2;
            word << 3 | u32::from(u.awd_out) & enabled
        })
    }
    pub fn irq(&self, i: usize) -> bool {
        let r = &self.units[i].regs;
        r[ISR] & r[IER] != 0
    }
    pub(crate) fn packed(&self) -> bool {
        matches!(self.ccr & 31, 1..=3 | 6 | 7) && self.ccr & (2 << 14) != 0
    }
    pub fn request(&self, i: usize) -> bool {
        if i < 2 && self.packed() && (i == 1 || self.units[1].regs[ISR] & EOC == 0) {
            return false;
        }
        let u = &self.units[i];
        u.dma_armed && u.regs[CFGR] & DMAEN != 0 && u.regs[ISR] & EOC != 0
    }
    pub fn dma_done(&mut self, i: usize) {
        let circular = if i == 0 && self.packed() {
            self.ccr & (1 << 13) != 0
        } else {
            self.units[i].regs[CFGR] & DMACFG != 0
        };
        if !circular {
            self.units[i].dma_armed = false;
        }
    }
    pub fn peek(&self, off: u32) -> u32 {
        match off {
            0x300 => self.units[0].regs[ISR] | self.units[1].regs[ISR] << 16,
            0x308 => self.ccr,
            0x30c if self.ccr >> 14 & 3 == 3 => {
                self.units[0].regs[DR] & 255 | (self.units[1].regs[DR] & 255) << 8
            }
            0x30c => self.units[0].regs[DR] | self.units[1].regs[DR] << 16,
            0..0x300 => self.units[(off >> 8) as usize]
                .regs
                .get((off as usize & 255) / 4)
                .copied()
                .unwrap_or(0),
            _ => 0,
        }
    }
    pub fn read(&mut self, off: u32, now: Tick) -> u32 {
        if off == 0x30c && self.ccr & 31 != 0 {
            for u in &mut self.units[..2] {
                u.acknowledge(now);
            }
        }
        if off < 0x300 && off & 255 == 0x40 {
            self.units[(off >> 8) as usize].acknowledge(now);
        }
        if off < 0x300 && (0x80..=0x8c).contains(&(off & 255)) {
            let u = &mut self.units[(off >> 8) as usize];
            if (off & 255) as usize / 4 == u.j.last {
                u.regs[ISR] &= !JEOC;
            }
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
            ISR => {
                u.regs[ISR] &= !(v & lanes);
                if v & lanes & EOC != 0 {
                    u.acknowledge(now);
                }
            }
            CR => {
                let mode = self.ccr & 31;
                let paired = match mode {
                    1..=3 => ADSTART | ADSTP | JADSTART | JADSTP,
                    5 | 9 => JADSTART | JADSTP,
                    6 | 7 => ADSTART | ADSTP,
                    _ => 0,
                };
                let cmd = value & paired & !old;
                if i == 0 && cmd != 0 {
                    let mut master = u.clone();
                    let mut slave = self.units[1].clone();
                    if cmd & ADSTART != 0 && self.ccr >> 14 & 3 == 1 {
                        return Err("unsupported ADC dual DFSDM output");
                    }
                    if slave.regs[CR] & ADEN == 0 {
                        return Err("unsupported ADC dual mode without ADC2");
                    }
                    let fields = CONT
                        | AUTDLY
                        | DISCEN
                        | (7 << 17)
                        | JDISCEN
                        | JQM
                        | JAUTO
                        | if matches!(mode, 5 | 9) { 0 } else { 0xfc0 };
                    slave.regs[CFGR] = (slave.regs[CFGR] & !fields) | (master.regs[CFGR] & fields);
                    if !matches!(mode, 6 | 7) {
                        slave.regs[JSQR] = (slave.regs[JSQR] & !0xfc) | (master.regs[JSQR] & 0xfc);
                    }
                    master.control(value, now, r, self.ccr, i)?;
                    if cmd & ADSTART != 0 {
                        slave.slave_delay = if matches!(mode, 3 | 7) {
                            let bits = 12 - 2 * (master.regs[CFGR] >> 3 & 3);
                            let cycles = (1 + (self.ccr >> 8 & 15)).min(bits);
                            master.sample_duration(master.channel(master.rank))
                                + 1
                                + u64::from(2 * cycles)
                        } else {
                            0
                        };
                    }
                    if cmd & JADSTART != 0
                        && matches!(mode, 2 | 9)
                        && master.regs[JSQR] & (3 << 6) == 0
                    {
                        return Err("ADC alternate mode requires injected hardware trigger");
                    }
                    slave.control(slave.regs[CR] | cmd, now, r, self.ccr, 1)?;
                    self.units[0] = master;
                    if cmd & JADSTART != 0 {
                        self.alternate_slave = false;
                    }
                    self.units[1] = slave;
                } else {
                    u.control(value, now, r, self.ccr, i)?;
                }
            }
            JSQR => u.jsqr_write(value, i, self.ccr)?,
            CALFACT if u.regs[CR] & (ADEN | ADSTART) != ADEN => {}
            // The active regular sequence must remain the one validated at ADSTART.
            3..=6 | 12..=15 | 24..=27 | 40 | 41 | 44 if u.regs[CR] & (ADSTART | JADSTART) != 0 => {}
            DIFSEL if u.regs[CR] & ADEN != 0 => {}
            _ => {
                if index == CFGR && (old ^ value) & JQDIS != 0 {
                    u.j.queue.flush(&mut u.regs[JSQR], true);
                    u.j.rank = 0;
                }
                if matches!(index, CFGR | CFGR2 | 12..=15) && old != value {
                    u.restart_sequence();
                }
                u.regs[index] = value;
            }
        }
        Ok(())
    }
    fn sources(&self) -> impl Iterator<Item = Source> + '_ {
        self.units
            .iter()
            .filter(|_| self.suspended.is_none())
            .flat_map(|u| {
                [
                    u.external().then(|| source(u.regs[CFGR])).flatten(),
                    u.injected_source(),
                ]
                .into_iter()
                .flatten()
            })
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
        self.trigger(now, |s, _| s.edges(i, e));
    }
    pub(crate) fn trigger(&mut self, now: Tick, edges: impl Fn(Source, bool) -> u32) {
        if self.suspended.is_some() {
            return;
        }
        let alternate = matches!(self.ccr & 31, 2 | 9);
        let target = usize::from(self.alternate_slave);
        for (i, u) in self.units.iter_mut().enumerate() {
            let wait = u.regs[CFGR] & AUTDLY != 0;
            if (u.phase == Phase::Idle || u.j.active)
                && u.external()
                && !(wait && u.regs[ISR] & EOC != 0)
                && let Some(s) = source(u.regs[CFGR])
                && edges(s, false) & (u.regs[CFGR] >> 10 & 3) != 0
            {
                if u.j.active {
                    u.j.resume = true;
                } else {
                    u.clock.restart();
                    u.first_sample(now);
                }
            }
            let paired = alternate && i < 2;
            if (!paired || i == target)
                && !u.j.active
                && !(wait && u.regs[ISR] & JEOS != 0)
                && let Some(s) = u.injected_source()
                && edges(s, true) & (u.regs[JSQR] >> 6 & 3) != 0
            {
                if paired {
                    self.alternate_slave = i == 0;
                }
                u.inject(now, u.phase != Phase::Idle);
            }
        }
    }
    pub fn connect_dac(&mut self, d: &mimop_stm32_common::ip::dac::Dac) {
        self.dac = std::array::from_fn(|i| d.voltage(i % 2, i >= 2, 3300));
    }
    fn opamp_output(&self, i: usize) -> Option<u32> {
        let c = self.opamp[i].csr;
        if c & 1 == 0 {
            return None;
        }
        if c & opamp::CALON != 0 {
            return Some(if self.opamp_read(i, 0) & opamp::CALOUT != 0 {
                3300
            } else {
                0
            });
        }
        let pos = if c & 1024 == 0 {
            self.inputs[4 + 6 * i]
        } else {
            self.dac[2 + i]
        }
        .unwrap_or(0);
        Some(match c >> 2 & 3 {
            3 => pos,
            2 => mimop_stm32_common::ip::comp::amplify(pos, 0, 2 << (c >> 4 & 3)),
            _ => {
                // The dedicated input of VM_SEL = 1 is absent from this package.
                let neg = if c & 0x300 == 0 {
                    self.inputs[5 + 6 * i]
                } else {
                    None
                };
                open_loop(pos, neg.unwrap_or(0))
            }
        })
    }
    pub fn opamp_read(&self, i: usize, offset: u32) -> u32 {
        let o = &self.opamp[i];
        if offset != 0 {
            return o.trim((offset / 4 - 1) as usize);
        }
        let c = o.csr;
        let pmos = c & opamp::CALSEL != 0;
        let reached = o.trimmed((c >> 1 & 1) as usize, c & opamp::USERTRIM != 0, pmos);
        // RM0351 §23.3.5: 0 to 1 for the N pair and 1 to 0 for the P pair.
        let out = c & 1 != 0 && c & opamp::CALON != 0 && reached != pmos;
        c | if out { opamp::CALOUT } else { 0 }
    }
    pub fn opamp_write(&mut self, i: usize, offset: u32, v: u32, mut lanes: u32) {
        if offset != 0 {
            return self.opamp[i].write_trim((offset / 4 - 1) as usize, v, lanes);
        }
        if self.opamp.iter().any(|o| o.csr & 1 != 0) {
            lanes &= !opamp::RANGE;
        }
        let o = &mut self.opamp[i];
        o.csr = merge(o.csr, v, lanes, opamp::MASK[i]);
    }
    pub fn sync(&mut self, now: Tick) {
        let opamp = [self.opamp_output(0), self.opamp_output(1)];
        for (i, u) in self.units.iter_mut().enumerate() {
            while u.due == Some(now) {
                u.advance(now, &self.inputs, self.internal, i, &self.dac, opamp);
            }
        }
    }
    pub fn valid(&self, now: Tick, enabled: bool) -> bool {
        let at = self.suspended.unwrap_or(now);
        self.suspended.is_none() == enabled
            && at <= now
            && self.internal.valid()
            && self.inputs.iter().flatten().all(|&mv| mv <= 3300)
            && self.ccr & !writable(0x308) == 0
            && self.opamp.iter().zip(opamp::MASK).all(|(o, m)| o.valid(m))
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
        if i != 2 && !matches!(ccr & 31, 0..=3 | 5..=7 | 9) {
            return Err("unsupported ADC dual mode");
        }
        if cfg & JAUTO != 0 {
            if cfg & (JQDIS | JDISCEN | DISCEN) != JQDIS || self.regs[JSQR] & (3 << 6) != 0 {
                return Err(
                    "unsupported ADC JAUTO with discontinuous mode, queue or injected trigger",
                );
            }
            self.validate_injected(self.regs[JSQR], i, ccr)?;
        }
        for rank in 0..=self.regs[SQR1] & 15 {
            self.validate_channel(self.channel(rank), i, ccr)?;
        }
        Ok(())
    }
    fn validate_channel(&self, ch: u32, i: usize, ccr: u32) -> Result<(), &'static str> {
        if self.regs[DIFSEL] & (1 << ch) != 0 && pad(i + 1, ch as u8 + 1).is_none() {
            return Err("unsupported ADC unbonded differential input");
        }
        if ch > 0 && self.regs[DIFSEL] & (1 << (ch - 1)) != 0 {
            return Err("unsupported ADC negative input reused as a channel");
        }
        match ch {
            0 if i == 0 && ccr & VREFEN != 0 => {}
            17 | 18 if i == 1 => {}
            17 if ccr & TSEN != 0 => {}
            18 if ccr & VBATEN != 0 => {}
            0 | 17 | 18 => return Err("ADC internal channel unavailable or disabled"),
            _ if pad(i + 1, ch as u8).is_some() => {}
            _ => return Err("unsupported ADC unbonded channel"),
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
        if v & DEEPPWD != 0 && v & ADVREGEN != 0 {
            return Err("ADC ADVREGEN requires DEEPPWD cleared");
        }
        if v & (ADCAL | ADEN | ADSTART) != 0
            && (old & ADVREGEN == 0 || self.phase == Phase::Regulator)
        {
            return Err("ADC regulator not ready before ADCAL/ADEN");
        }
        if v & ADVREGEN == 0 {
            self.stop_injected(now);
            self.restart_sequence();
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
        if v & JADSTP != 0 && old & JADSTART != 0 {
            self.stop_injected(now);
        }
        if v & ADSTP != 0 && old & ADSTART != 0 {
            self.j.resume = false;
            self.j.saved_sum = 0;
            self.j.saved_samples = 0;
            if self.regs[CFGR] & JAUTO != 0 {
                self.stop_injected(now);
            }
            if !self.j.active {
                self.restart_sequence();
                self.idle();
            } else {
                self.rank = 0;
            }
            self.regs[CR] &= !ADSTART;
        }
        if v & ADDIS != 0 && self.regs[CR] & (ADSTART | JADSTART) == 0 && old & ADEN != 0 {
            self.stop_injected(now);
            self.restart_sequence();
            self.idle();
            self.regs[CR] &= !ADEN;
            self.awd_out = 0;
            return Ok(());
        }
        if self.phase == Phase::Calibration || v & (ADSTP | JADSTP) != 0 {
            return Ok(());
        }
        let start = v & !old & (ADSTART | JADSTART);
        if start != 0 {
            if old & ADEN == 0 || self.phase == Phase::Enable {
                return Err("ADSTART before ADC ready");
            }
            if old & (ADSTART | JADSTART) == 0 {
                self.clock = Clock::new(r, ccr)?;
            }
            if start & ADSTART != 0 {
                self.validate_sequence(i, ccr)?;
                self.dma_armed = self.regs[CFGR] & DMAEN != 0;
                self.regs[CR] |= ADSTART;
                if !self.external() {
                    if self.j.active {
                        self.j.resume = true;
                    } else {
                        self.first_sample(now);
                    }
                }
            }
            if start & JADSTART != 0 {
                if self.regs[CFGR] & JAUTO != 0 {
                    return Err("ADC JAUTO with JADSTART");
                }
                if self.regs[CFGR] & JQDIS != 0 {
                    self.validate_injected(self.regs[JSQR], i, ccr)?;
                }
                self.regs[CR] |= JADSTART;
                if self.regs[CFGR] & JQDIS != 0 && self.injected_source().is_none() {
                    self.inject(now, self.phase != Phase::Idle);
                }
            }
            return Ok(());
        }
        if old & (ADSTART | JADSTART) != 0 {
            return Ok(());
        }
        if v & ADCAL != 0 {
            if (v | old) & ADEN != 0 {
                return Err("ADCAL requires ADEN cleared");
            }
            self.clock = Clock::new(r, ccr)?;
            self.schedule(now, Phase::Calibration, CAL_HALF_CYCLES);
        } else if v & ADEN != 0 && old & ADEN == 0 {
            self.clock = Clock::new(r, ccr)?;
            // Nominal ADRDY latency of four ADC clocks.
            self.schedule(now, Phase::Enable, ENABLE_HALF_CYCLES);
        }
        self.regs[CR] = (v & (ADCALDIF | ADCAL | ADVREGEN | ADEN | ADSTART)) | (old & ADEN);
        Ok(())
    }
    fn restart_sequence(&mut self) {
        self.rank = 0;
        self.samples = 0;
        self.sum = 0;
    }
    fn acknowledge(&mut self, now: Tick) {
        self.regs[ISR] &= !EOC;
        if self.phase == Phase::WaitRead {
            self.clock.restart();
            self.sample(now);
        }
    }
    fn ratio(&self) -> u32 {
        if self.regs[CFGR2] & (1 << u32::from(self.j.active)) == 0 {
            1
        } else {
            2 << ((self.regs[CFGR2] >> 2) & 7)
        }
    }
    fn end_subgroup(&mut self) {
        if !self.external() {
            self.regs[CR] &= !ADSTART;
        }
        self.idle();
    }
    fn watchdogs(&mut self, ch: u32, code: u32) {
        let cfg = self.regs[CFGR];
        let guarded = [
            cfg & 1 << (23 + u32::from(self.j.active)) != 0
                && (cfg & 1 << 22 == 0 || (cfg >> 26) & 31 == ch),
            self.regs[AWD2CR] & 1 << ch != 0,
            self.regs[AWD3CR] & 1 << ch != 0,
        ];
        for (w, enabled) in guarded.into_iter().enumerate() {
            let mask = if w == 0 { 4095 } else { 255 };
            let data = if w == 0 { code } else { code >> 4 };
            let window = self.regs[8 + w];
            if !enabled {
                continue;
            }
            let outside = data < (window & mask) || data > ((window >> 16) & mask);
            if outside {
                self.regs[ISR] |= 1 << (7 + w);
            }
            self.awd_out = self.awd_out & !(1 << w) | u8::from(outside) << w;
        }
    }
    fn result(&mut self, code: u16, truncate: u32, now: Tick) -> Option<u32> {
        let ch = self.active_channel();
        let data = u32::from(code) >> truncate;
        if self.regs[CFGR2] & (1 << u32::from(self.j.active)) != 0 {
            self.samples += 1;
            self.sum += data;
            if self.samples < self.ratio() {
                if !self.j.active && self.regs[CFGR2] & 0x202 == 0x200 {
                    self.end_subgroup();
                } else {
                    self.sample(now);
                }
                return None;
            }
            self.samples = 0;
            let value = (std::mem::take(&mut self.sum) >> ((self.regs[CFGR2] >> 5) & 15)) & 65535;
            self.watchdogs(ch, value >> 4);
            return Some(value);
        }
        self.watchdogs(ch, data << truncate);
        if self.regs[CFGR2] & 3 != 0 {
            return Some(data);
        }
        let offset = self.regs[24..28].iter().find(|&&r| r >> 26 == (32 | ch));
        let value = data.wrapping_sub((offset.copied().unwrap_or(0) & 4095) >> truncate);
        let shift = if self.regs[CFGR] & ALIGN == 0 {
            0
        } else {
            let padding = if truncate == 6 { 2 } else { 4 + truncate };
            padding - u32::from(offset.is_some())
        };
        Some((value << shift) & 65535)
    }
    fn continue_regular(&mut self, now: Tick) {
        if self.regs[CFGR] & AUTDLY != 0 && self.regs[ISR] & EOC != 0 {
            self.phase = Phase::WaitRead;
            self.due = None;
        } else {
            self.sample(now);
        }
    }
    fn idle(&mut self) {
        self.phase = Phase::Idle;
        self.due = None;
    }
    fn schedule(&mut self, now: Tick, phase: Phase, half_cycles: u64) {
        self.phase = phase;
        self.due = self.clock.after(now, half_cycles);
    }
    fn first_sample(&mut self, now: Tick) {
        self.schedule(
            now,
            Phase::Sample,
            self.slave_delay + self.sample_duration(self.active_channel()),
        );
    }
    fn sample(&mut self, now: Tick) {
        self.schedule(
            now,
            Phase::Sample,
            self.sample_duration(self.active_channel()),
        );
    }
    fn sample_duration(&self, ch: u32) -> u64 {
        let smp = self.regs[SMPR1 + (ch / 10) as usize] >> (3 * (ch % 10)) & 7;
        [5, 13, 25, 49, 95, 185, 495, 1281][smp as usize]
    }
    fn advance(
        &mut self,
        now: Tick,
        inputs: &[Option<u32>; 16],
        internal: mimop_stm32_common::ip::adc::Internal,
        i: usize,
        dac: &[Option<u32>; 4],
        opamp: [Option<u32>; 2],
    ) {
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
                let ch = self.active_channel();
                // At 30 C the sensor produces TS_CAL1 codes at the 3 V factory reference.
                let pad = |idx: usize| {
                    if i < 2 && matches!(idx, 7 | 14) {
                        opamp[usize::from(idx == 14)].or(inputs[idx]).unwrap_or(0)
                    } else if i < 2 && (8..10).contains(&idx) {
                        dac[idx - 8].or(inputs[idx]).unwrap_or(0)
                    } else {
                        inputs[idx].unwrap_or(0)
                    }
                };
                let code = match ch {
                    17 | 18 if i == 1 => (dac[ch as usize - 15].unwrap_or(0) * 4095 + 1650) / 3300,
                    _ if self.regs[DIFSEL] & (1 << ch) != 0 => {
                        let pos = pad(ch as usize - 1);
                        let neg = pad(ch as usize);
                        ((3300 + pos - neg) * 4095 + 3300) / 6600
                    }
                    17 if internal.temperature.is_none() => (TS_CAL1 * 3000 + 1650) / 3300,
                    _ => {
                        let mv = match ch {
                            0 => internal.reference.unwrap_or(1212),
                            17 => internal.temperature.unwrap(),
                            18 => internal.battery.unwrap_or(3300) / 3,
                            _ => pad(ch as usize - 1),
                        };
                        (mv * 4095 + 1650) / 3300
                    }
                };
                if !self.j.active {
                    self.regs[ISR] |= EOSMP;
                }
                self.schedule(now, Phase::Convert(code as u16), 25 - 2 * truncate as u64);
                return;
            }
            Phase::Convert(code) => {
                let Some(data) = self.result(code, truncate, now) else {
                    return;
                };
                if self.j.active {
                    self.finish_injected(now, data);
                    return;
                }
                let overrun = self.regs[ISR] & EOC != 0;
                if overrun {
                    self.regs[ISR] |= OVR;
                }
                if !overrun || cfg & OVRMOD != 0 {
                    self.regs[DR] = data;
                }
                self.regs[ISR] |= EOC;
                self.rank += 1;
                let end = self.rank > self.regs[SQR1] & 15;
                let triggered = self.regs[CFGR2] & 0x201 == 0x201;
                let subgroup = cfg & DISCEN != 0 && self.rank.is_multiple_of(1 + ((cfg >> 17) & 7));
                if end {
                    self.regs[ISR] |= EOS;
                    self.rank = 0;
                }
                if end && cfg & JAUTO != 0 {
                    self.inject(now, cfg & CONT != 0);
                } else if triggered || subgroup || end && cfg & (CONT | DISCEN) != CONT {
                    self.end_subgroup();
                } else {
                    self.continue_regular(now);
                }
                return;
            }
            Phase::WaitRead | Phase::Idle => unreachable!(),
        }
        self.idle();
    }
    fn valid(&self, now: Tick, i: usize) -> bool {
        if self.slave_delay > 1306 {
            return false;
        }
        let cr = self.regs[CR];
        let remaining = self.due.map_or(0, |t| t.0.saturating_sub(now.0));
        self.regs.iter().enumerate().all(|(n, &v)| {
            let mask = match n {
                DR | 32..=35 => 65535,
                9 | 10 => 0x0fff00ff,
                _ => writable(n as u32 * 4),
            };
            v & !mask == 0
        }) && self.due.is_some() == !matches!(self.phase, Phase::Idle | Phase::WaitRead)
            && self.due.is_none_or(|t| t > now)
            && (cr & ADCAL != 0) == (self.phase == Phase::Calibration)
            && self.valid_injection(i)
            && (cr & ADSTART != 0)
                == (self.external()
                    || self.j.resume
                    || self.j.active && self.regs[CFGR] & JAUTO != 0
                    || !self.j.active
                        && matches!(
                            self.phase,
                            Phase::Sample | Phase::Convert(_) | Phase::WaitRead
                        ))
            && cr & !(ADCAL | ADCALDIF | DEEPPWD | ADVREGEN | ADEN | ADSTART | JADSTART) == 0
            && (cr & DEEPPWD == 0 || cr & ADVREGEN == 0)
            && ((self.phase == Phase::Idle && cr & ADEN == 0) || cr & ADVREGEN != 0)
            && self.rank <= self.regs[SQR1] & 15
            && self.samples < self.ratio()
            && self.sum <= 4095 * self.samples
            && match self.phase {
                Phase::WaitRead if self.regs[ISR] & EOC == 0 || self.regs[CFGR] & AUTDLY == 0 => {
                    false
                }
                Phase::Idle | Phase::WaitRead
                    if self.external() || self.phase == Phase::WaitRead =>
                {
                    cr & ADEN != 0
                        && self.clock.valid(0, 0)
                        && (cr & ADSTART == 0
                            || self.validate_sequence(i, VREFEN | TSEN | VBATEN).is_ok())
                }
                Phase::Idle => true,
                Phase::WaitRead => false,
                Phase::Regulator => remaining <= 1600 && cr & ADEN == 0,
                Phase::Calibration => {
                    self.clock.valid(remaining, CAL_HALF_CYCLES) && cr & ADEN == 0
                }
                Phase::Enable => self.clock.valid(remaining, ENABLE_HALF_CYCLES) && cr & ADEN != 0,
                Phase::Sample | Phase::Convert(_) => {
                    self.clock.valid(
                        remaining,
                        if self.phase == Phase::Sample {
                            1281 + self.slave_delay
                        } else {
                            25
                        },
                    ) && cr & ADEN != 0
                        && self.rank <= self.regs[SQR1] & 15
                        && (cr & ADSTART == 0
                            || self.validate_sequence(i, VREFEN | TSEN | VBATEN).is_ok())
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
