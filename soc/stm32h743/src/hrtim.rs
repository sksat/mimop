//! RM0433 §37. A single deadline orders simultaneous matches across all six counters.
use mimop::time::Tick;
use serde::{Deserialize, Serialize};

pub(crate) const GATE: (u32, u32) = (crate::rcc::registers::APB2ENR, 29);
const CMP: [usize; 4] = [7, 9, 10, 11];

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit {
    regs: [u32; 27],
    phase: u64,
    repetition: u32,
    running: bool,
}
impl Default for Unit {
    fn default() -> Self {
        let mut regs = [0; 27];
        regs[5] = 0xffdf;
        Self {
            regs,
            phase: 0,
            repetition: 0,
            running: false,
        }
    }
}
impl Unit {
    fn divider(&self, clock: u64) -> u64 {
        clock << (self.regs[0] & 7).saturating_sub(5)
    }
    fn deadline(&self, clock: u64) -> Option<u64> {
        if !self.running || clock == 0 {
            return None;
        }
        let cnt = self.regs[4];
        let mut end = if self.regs[5] > cnt {
            self.regs[5]
        } else {
            65536
        };
        for c in CMP {
            let value = self.regs[c];
            if value > cnt {
                end = end.min(value);
            }
        }
        Some(u64::from(end - cnt) * self.divider(clock) - self.phase)
    }
    fn advance(&mut self, dt: u64, clock: u64) -> u32 {
        if !self.running || clock == 0 {
            return 0;
        }
        let div = self.divider(clock);
        let ticks = self.phase + dt;
        self.phase = ticks % div;
        let count = self.regs[4] + (ticks / div) as u32;
        if count == self.regs[4] {
            return 0;
        }
        self.regs[4] = count & 65535;
        let mut events = 0;
        for (i, c) in CMP.into_iter().enumerate() {
            if self.regs[c] == count {
                events |= 1 << i;
            }
        }
        if count == self.regs[5] {
            events |= 1 << 13;
            if self.regs[0] & 8 != 0 {
                self.regs[4] = 0;
            } else {
                self.running = false;
            }
            if self.repetition == 0 {
                self.repetition = self.regs[6];
                events |= 16;
            } else {
                self.repetition -= 1;
            }
        }
        events
    }
    fn output(&mut self, ch: usize, active: bool) -> u32 {
        let bit = 1 << (20 + ch);
        if active {
            self.regs[1] |= bit;
        } else {
            self.regs[1] &= !bit;
        }
        1 << (9 + 2 * ch + usize::from(!active))
    }
    fn capture(&mut self, ch: usize) {
        self.regs[12 + ch] = self.regs[4];
        self.regs[1] |= 128 << ch;
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Hrtim {
    units: [Unit; 6],
    adc: [u32; 4],
    pub(crate) requests: u8,
    pub(crate) pulses: u8,
    clock: u64,
    anchor: u64,
}
impl Hrtim {
    pub(crate) fn configure(&mut self, at: Tick, clock: u64) {
        self.sync(at);
        if self.clock != clock {
            for u in &mut self.units {
                u.phase = 0;
            }
            self.clock = clock;
        }
    }
    pub(crate) fn deadline(&self) -> Option<Tick> {
        self.units
            .iter()
            .filter_map(|u| u.deadline(self.clock))
            .min()
            .and_then(|n| self.anchor.checked_add(n))
            .map(Tick)
    }
    pub(crate) fn irq(&self, i: usize) -> bool {
        let r = &self.units[i].regs;
        r[1] & r[3] & 0x3fff != 0
    }
    pub(crate) fn sync(&mut self, at: Tick) {
        while self.anchor < at.0 {
            let end = self.deadline().unwrap_or(at).min(at);
            let dt = end.0 - self.anchor;
            self.anchor = end.0;
            let mut events = [0; 6];
            for (u, e) in self.units.iter_mut().zip(&mut events) {
                *e = u.advance(dt, self.clock);
            }
            self.units[0].regs[1] |= events[0] & 31;
            self.requests |= u8::from(events[0] & (self.units[0].regs[3] >> 16) != 0);
            let master = (events[0] & 15) << 8 | (events[0] & 8192) >> 6;
            let mut captures = 0;
            for (i, u) in self.units.iter_mut().enumerate().skip(1) {
                let mut e = events[i];
                let signals = master | (e & 15) << 3 | (e & 8192) >> 11;
                for ch in 0..2 {
                    let set = u.regs[15 + ch * 2] & signals != 0;
                    let reset = u.regs[16 + ch * 2] & signals != 0;
                    if set || reset {
                        e |= u.output(ch, !reset);
                    }
                }
                u.regs[1] |= e;
                if e & (u.regs[3] >> 16) != 0 {
                    self.requests |= 1 << i;
                }
                captures |= ((e & 3) << 2 | (e >> 9 & 3)) << (12 + 4 * (i - 1));
            }
            if self.adc != [0; 4] {
                self.adc_events(events);
            }
            if captures != 0 {
                for (i, u) in self.units.iter_mut().enumerate().skip(1) {
                    for ch in 0..2 {
                        if u.regs[23 + ch] & captures != 0 {
                            u.capture(ch);
                            if u.regs[3] & (1 << (23 + ch)) != 0 {
                                self.requests |= 1 << i;
                            }
                        }
                    }
                }
            }
        }
    }
    // RM0433 §§37.5.54–57 pack the five local event sets differently for each pair.
    fn adc_events(&mut self, events: [u32; 6]) {
        let master = events[0] & 15 | (events[0] >> 9 & 16);
        let mut sources = [master; 2];
        for (i, e) in events[1..].iter().enumerate() {
            let rollover = e >> 13 & 1;
            let local = (e >> 1 & 7) | rollover << 3;
            sources[0] |=
                (local | if i < 2 { rollover << 4 } else { 0 }) << [10, 15, 20, 24, 28][i];
            sources[1] |= (local | if matches!(i, 2 | 3) { rollover << 4 } else { 0 })
                << [10, 14, 18, 23, 28][i];
        }
        for (i, mask) in self.adc.iter().enumerate() {
            if mask & sources[i % 2] != 0 {
                self.pulses |= 1 << i;
            }
        }
    }
    pub(crate) fn read(&self, off: u32) -> u32 {
        if (0x3bc..=0x3c8).contains(&off) {
            return self.adc[((off - 0x3bc) / 4) as usize];
        }
        let i = (off / 128) as usize;
        let word = (off % 128 / 4) as usize;
        self.units
            .get(i)
            .and_then(|u| u.regs.get(word))
            .copied()
            .unwrap_or(0)
    }
    pub(crate) fn write(&mut self, off: u32, v: u32) -> Result<(), &'static str> {
        let i = (off / 128) as usize;
        let w = (off % 128 / 4) as usize;
        if (0x3bc..=0x3c8).contains(&off) {
            if v & 0x3e0 != 0 {
                return Err("HRTIM external ADC event");
            }
            self.adc[((off - 0x3bc) / 4) as usize] = v;
            return Ok(());
        }
        if off == 0x384 {
            let enabled = self.units[0].regs[0] >> 16;
            for (j, u) in self.units.iter_mut().enumerate() {
                if v & (256 << j) != 0 && enabled & (1 << j) != 0 {
                    u.phase = 0;
                    u.regs[4] = 0;
                    u.running = true;
                    if j != 0 {
                        u.regs[1] |= 8192;
                    }
                }
                if v & (1 << j) != 0 {
                    u.regs[1] |= 64;
                }
            }
            return Ok(());
        }
        if i >= 6 || w >= 27 {
            return if v == 0 {
                Ok(())
            } else {
                Err("HRTIM common control")
            };
        }
        let enabled = self.units[0].regs[0] >> 16;
        let u = &mut self.units[i];
        match w {
            0 => {
                let mask = if i == 0 { 0x3f001f } else { 31 };
                if v & !mask != 0 {
                    return Err("HRTIM control mode");
                }
                if enabled & (1 << i) != 0 && (u.regs[0] ^ v) & 7 != 0 {
                    return Err("HRTIM live prescaler change");
                }
                u.regs[0] = v;
                if i == 0 {
                    for (j, t) in self.units.iter_mut().enumerate() {
                        if v & (65536 << j) == 0 {
                            t.running = false;
                        } else if enabled & (1 << j) == 0 {
                            if t.regs[0] & 7 < 5 {
                                return Err("HRTIM reserved prescaler");
                            }
                            t.repetition = t.regs[6];
                            t.running = t.regs[0] & 8 != 0;
                        }
                    }
                }
            }
            1 => {}
            2 => u.regs[1] &= !(v & 0x3fff),
            3 => {
                u.regs[w] = v & if i == 0 { 0x005f005f } else { 0x3fdf3fdf };
            }
            4 => u.regs[w] = v & 65535,
            5 | 7 | 9..=11 => {
                let value = v & 65535;
                if !(3..=0xffdf).contains(&value) && (w == 5 || value != 0) {
                    return Err("HRTIM period or comparison out of range");
                }
                u.regs[w] = value;
            }
            6 => u.regs[w] = v & 255,
            12 | 13 if i != 0 => {}
            15..=18 if i != 0 => {
                if v & !0xffd != 0 {
                    return Err("HRTIM output event source");
                }
                u.regs[w] = v & !1;
                if v & 1 != 0 {
                    let flag = u.output((w - 15) / 2, w % 2 != 0);
                    u.regs[1] |= flag;
                }
            }
            23 | 24 if i != 0 => {
                if v & 0xffe != 0 {
                    return Err("HRTIM external or update capture");
                }
                u.regs[w] = v & !1;
                if v & 1 != 0 {
                    u.capture(w - 23);
                }
            }
            _ if v != 0 => return Err("HRTIM timing unit option"),
            _ => {}
        }
        Ok(())
    }
}
