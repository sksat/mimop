//! RM0433 §37. A single deadline orders simultaneous matches across all six counters.
mod burst;
mod events;
mod inputs;
use mimop::time::Tick;
use serde::{Deserialize, Serialize};

pub(crate) const GATE: (u32, u32) = (crate::rcc::registers::APB2ENR, 29);
const CMP: [usize; 4] = [7, 9, 10, 11];

// RM0433 Table 310. Each destination selects nine of the twenty compare events.
const ADJACENT: [[(usize, u32); 9]; 5] = [
    [
        (2, 1),
        (2, 2),
        (2, 4),
        (3, 2),
        (3, 3),
        (4, 1),
        (4, 2),
        (5, 3),
        (5, 4),
    ],
    [
        (1, 1),
        (1, 2),
        (1, 4),
        (3, 3),
        (3, 4),
        (4, 3),
        (4, 4),
        (5, 1),
        (5, 2),
    ],
    [
        (1, 2),
        (1, 3),
        (2, 2),
        (2, 3),
        (4, 2),
        (4, 4),
        (5, 2),
        (5, 3),
        (5, 4),
    ],
    [
        (1, 1),
        (1, 4),
        (2, 2),
        (2, 4),
        (3, 1),
        (3, 3),
        (3, 4),
        (5, 1),
        (5, 4),
    ],
    [
        (1, 3),
        (1, 4),
        (2, 3),
        (2, 4),
        (3, 1),
        (3, 2),
        (4, 1),
        (4, 2),
        (4, 4),
    ],
];

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit {
    regs: [u32; 27],
    phase: u64,
    repetition: u32,
    running: bool,
    dead_until: u64,
    start_until: [u64; 2],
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
            dead_until: 0,
            start_until: [0; 2],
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
    fn output(&mut self, ch: usize, active: bool, at: u64, clock: u64) -> u32 {
        if (self.regs[1] & (1 << (20 + ch)) != 0) == active {
            return 0;
        }
        if ch == 0 && self.regs[25] & 256 != 0 {
            let dt = self.regs[14];
            let period = clock << ((dt >> 10 & 7).saturating_sub(3));
            let count = dt >> (if active { 0 } else { 16 }) & 511;
            self.dead_until = at.saturating_add(period * u64::from(count));
        }
        if self.regs[25] & (64 << (16 * ch)) != 0 {
            let width = 16 * (1 + u64::from(self.regs[22] >> 7 & 15));
            self.start_until[ch] = if active {
                at.saturating_add(width * clock)
            } else {
                0
            };
        }
        let bit = 1 << (20 + ch);
        if active {
            self.regs[1] |= bit;
        } else {
            self.regs[1] &= !bit;
        }
        1 << (9 + 2 * ch + usize::from(!active))
    }
    fn update(&mut self) -> u8 {
        self.regs[1] |= 64;
        (1 << (self.regs[0] >> 25 & 3)) >> 1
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
    external: events::Events,
    bm: burst::Burst,
    burst: [u32; 6],
    cursor: u8,
    outputs: u32,
    pub(crate) flt: [u32; 2],
    faults: [inputs::Filter; 5],
    faulted: u32,
    system_fault: bool,
    isr: u32,
    ier: u32,
    pub(crate) requests: u8,
    pub(crate) pulses: u8,
    pub(crate) dac: u8,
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
            for f in self.faults.iter_mut().chain(&mut self.external.filters) {
                f.next = None;
            }
            self.bm.phase = 0;
            self.clock = clock;
        }
    }
    pub(crate) fn deadline(&self) -> Option<Tick> {
        self.units
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.bm.held(*i))
            .filter_map(|(_, u)| u.deadline(self.clock))
            .chain(self.bm.deadline(self.clock))
            .min()
            .and_then(|n| self.anchor.checked_add(n))
            .into_iter()
            .chain(
                self.units
                    .iter()
                    .flat_map(|u| [u.dead_until, u.start_until[0], u.start_until[1]])
                    .filter(|&at| at > self.anchor && self.clock != 0),
            )
            .chain(
                self.faults
                    .iter()
                    .chain(&self.external.filters[5..])
                    .filter_map(|f| f.next)
                    .filter(|_| self.clock != 0),
            )
            .chain(self.external.delayed.front().map(|x| x.0))
            .min()
            .map(Tick)
    }
    pub(crate) fn system_fault(&mut self, active: bool) {
        if active && !self.system_fault {
            self.isr |= 32;
        }
        self.system_fault = active;
        self.apply_faults();
    }
    pub(crate) fn drive(&self, line: usize) -> Option<bool> {
        let control = self.units[1 + line / 2].regs[25] >> (16 * (line % 2));
        if self.faulted & (1 << line) != 0 {
            return match control & 48 {
                16 => Some(control & 2 == 0),
                32 => Some(control & 2 != 0),
                _ => None,
            };
        }
        Some(self.pad(line))
    }
    fn pad(&self, line: usize) -> bool {
        let u = &self.units[1 + line / 2];
        let ch = line % 2;
        let control = u.regs[25];
        if self.outputs & (1 << line) == 0 {
            return control & (8 << (16 * ch)) != 0;
        }
        if self.bm.waiting & (1 << line) != 0 {
            return (control >> (16 * ch) & 8 != 0) ^ (control >> (16 * ch) & 2 != 0);
        }
        let active = if control & 256 == 0 {
            u.regs[1] & (1 << (20 + ch)) != 0
        } else if u.dead_until > self.anchor {
            let rising = u.regs[1] & (1 << 20) != 0;
            u.regs[14] & (1 << if rising { 9 } else { 25 }) != 0
        } else {
            (u.regs[1] & (1 << 20) != 0) ^ (ch == 1)
        };
        let active =
            active && (control & (64 << (16 * ch)) == 0 || self.anchor < u.start_until[ch]);
        active ^ (control & (2 << (16 * ch)) != 0)
    }
    pub(crate) fn irq(&self, i: usize) -> bool {
        if i == 6 {
            return self.isr & self.ier != 0;
        }
        let r = &self.units[i].regs;
        r[1] & r[3] & 0x3fff != 0
    }
    pub(crate) fn sync(&mut self, at: Tick) {
        while self.anchor < at.0 {
            let end = self.deadline().unwrap_or(at).min(at);
            let dt = end.0 - self.anchor;
            self.anchor = end.0;
            self.sample_due();
            self.bm.advance_clock(dt, self.clock);
            let mut events = [0; 6];
            for (i, (u, e)) in self.units.iter_mut().zip(&mut events).enumerate() {
                if self.bm.held(i) {
                    continue;
                }
                *e = u.advance(dt, self.clock);
                let rep = if i == 0 { 1 << 29 } else { 1 << 17 };
                if *e & 16 != 0 && u.regs[0] & rep != 0
                    || i != 0 && *e & 8192 != 0 && u.regs[0] & (1 << 18) != 0
                {
                    self.dac |= u.update();
                    *e |= 64;
                }
            }
            let edges = self.external.due(self.anchor, self.clock);
            self.dispatch(events, edges);
        }
    }
    fn dispatch(&mut self, events: [u32; 6], edges: u32) {
        let (extra, mut local) = self.qualify(edges);
        self.burst_events(events, local);
        self.units[0].regs[1] |= events[0] & 31;
        self.requests |= u8::from(events[0] & (self.units[0].regs[3] >> 16) != 0);
        let master = (events[0] & 15) << 8 | (events[0] & 8192) >> 6;
        let mut captures = 0;
        let enabled = self.units[0].regs[0] >> 16;
        for (i, u) in self.units.iter_mut().enumerate().skip(1) {
            let mut e = events[i];
            local[i - 1] |= (e & 64) >> 5;
            if enabled & (1 << i) != 0 {
                let mut signals =
                    (e & 64) << 25 | extra[i - 1] | master | (e & 15) << 3 | (e & 8192) >> 11;
                for (n, (source, cmp)) in ADJACENT[i - 1].iter().copied().enumerate() {
                    signals |= (events[source] >> (cmp - 1) & 1) << (12 + n);
                }
                for ch in 0..2 {
                    let set = u.regs[15 + ch * 2] & signals;
                    let reset = u.regs[16 + ch * 2] & signals;
                    if set | reset != 0 {
                        if !self.bm.idle {
                            self.bm.waiting &= !(1 << (2 * (i - 1) + ch));
                        }
                        let high = u.regs[1] & (1 << (20 + ch)) != 0;
                        let active = reset & !set == 0 && (set & !reset != 0 || !high);
                        e |= u.output(ch, active, self.anchor, self.clock);
                    }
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
        if captures != 0 || local != [0; 5] {
            for (i, u) in self.units.iter_mut().enumerate().skip(1) {
                for ch in 0..2 {
                    if u.regs[23 + ch] & (captures | local[i - 1]) != 0 {
                        u.capture(ch);
                        if u.regs[3] & (1 << (23 + ch)) != 0 {
                            self.requests |= 1 << i;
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
    pub(crate) fn burst_remaining(&self) -> u32 {
        self.burst
            .iter()
            .map(|mask| mask.count_ones())
            .sum::<u32>()
            .saturating_sub(u32::from(self.cursor))
    }

    // RM0433 Fig. 334. Skip status, capture and reserved slots in each unit.
    fn burst_write(&mut self, value: u32) -> Result<(), &'static str> {
        const WORDS: [u32; 21] = [
            0, 2, 3, 4, 5, 6, 7, 9, 10, 11, 14, 15, 16, 17, 18, 19, 20, 21, 22, 25, 26,
        ];
        let mut skip = u32::from(self.cursor);
        for (i, mut mask) in self.burst.into_iter().enumerate() {
            if skip >= mask.count_ones() {
                skip -= mask.count_ones();
                continue;
            }
            for _ in 0..skip {
                mask &= mask - 1;
            }
            let word = *WORDS
                .get(mask.trailing_zeros() as usize)
                .ok_or("HRTIM invalid burst mask")?;
            self.write(i as u32 * 128 + 4 * word, value)?;
            self.cursor = if self.burst_remaining() == 1 {
                0
            } else {
                self.cursor + 1
            };
            return Ok(());
        }
        Err("HRTIM burst without selected registers")
    }

    pub(crate) fn read(&self, off: u32) -> u32 {
        if (0x3a0..=0x3ac).contains(&off) {
            return self.bm.read(off);
        }
        if (0x3b0..=0x3b8).contains(&off) {
            return self.external.regs[((off - 0x3b0) / 4) as usize];
        }
        if (0x3d8..=0x3ec).contains(&off) {
            return self.burst[((off - 0x3d8) / 4) as usize];
        }
        if (0x3bc..=0x3c8).contains(&off) {
            return self.adc[((off - 0x3bc) / 4) as usize];
        }
        if matches!(off, 0x3d0 | 0x3d4) {
            return self.flt[((off - 0x3d0) / 4) as usize];
        }
        if off == 0x388 {
            return self.isr;
        }
        if off == 0x390 {
            return self.ier;
        }
        if off == 0x39c {
            return self.faulted;
        }
        if off == 0x394 {
            return self.outputs;
        }
        let i = (off / 128) as usize;
        if i > 0 && i < 6 && off % 128 == 32 {
            let r = &self.units[i].regs;
            return r[6] << 16 | r[7];
        }
        if i > 0 && i < 6 && off % 128 == 4 {
            return self.units[i].regs[1]
                | (u32::from(self.drive(2 * i - 2).unwrap_or(false)) << 18)
                | (u32::from(self.drive(2 * i - 1).unwrap_or(false)) << 19);
        }
        let word = (off % 128 / 4) as usize;
        self.units
            .get(i)
            .and_then(|u| u.regs.get(word))
            .copied()
            .unwrap_or(0)
    }
    pub(crate) fn write(&mut self, off: u32, v: u32) -> Result<(), &'static str> {
        if (0x3a0..=0x3ac).contains(&off) {
            return self.write_burst_mode(off, v);
        }
        let i = (off / 128) as usize;
        let w = (off % 128 / 4) as usize;
        if (0x3b0..=0x3b8).contains(&off) {
            return self.external.write(
                ((off - 0x3b0) / 4) as usize,
                v,
                self.units[0].regs[0] >> 16,
            );
        }
        if (0x3bc..=0x3c8).contains(&off) {
            self.adc[((off - 0x3bc) / 4) as usize] = v;
            return Ok(());
        }
        if (0x3d8..=0x3ec).contains(&off) {
            let unit = ((off - 0x3d8) / 4) as usize;
            self.burst[unit] = v & if unit == 0 { 0x3ff } else { 0x1fffff };
            self.cursor = 0;
            return Ok(());
        }
        if off == 0x3f0 {
            return self.burst_write(v);
        }
        if matches!(off, 0x3d0 | 0x3d4) {
            return self.write_filter(((off - 0x3d0) / 4) as usize, v);
        }
        if off == 0x38c {
            self.isr &= !v;
            return Ok(());
        }
        if off == 0x390 {
            if v & !0x2003f != 0 {
                return Err("HRTIM common interrupt source");
            }
            self.ier = v;
            return Ok(());
        }
        if off == 0x394 || off == 0x398 {
            if off == 0x394 {
                self.faulted &= !v;
                self.outputs |= v & 1023;
                self.apply_faults();
            } else {
                self.outputs &= !v;
            }
            return Ok(());
        }
        if off == 0x384 {
            let mut events = [0; 6];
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
                    self.dac |= u.update();
                    events[j] = 64;
                }
            }
            if v & 63 != 0 {
                self.dispatch(events, 0);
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
                let mask = if i == 0 { 0x263f001f } else { 0x0606001f };
                if v & !mask != 0 {
                    return Err("HRTIM control mode");
                }
                if enabled & (1 << i) != 0 && (u.regs[0] ^ v) & 7 != 0 {
                    return Err("HRTIM live prescaler change");
                }
                if (u.regs[0] ^ v) & 7 != 0 {
                    u.phase = 0;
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
                    self.start_events(enabled ^ (v >> 16))?;
                }
            }
            1 => {}
            2 => u.regs[1] &= !(v & 0x3fff),
            3 => {
                u.regs[w] = v & if i == 0 { 0x005f005f } else { 0x3fdf3fdf };
            }
            4 => u.regs[w] = v & 65535,
            8 if i != 0 => {
                self.write(off - 4, v & 65535)?;
                self.units[i].regs[6] = (v >> 16) & 255;
            }
            5 | 7 | 9..=11 => {
                let value = v & 65535;
                if !(3..=0xffdf).contains(&value) && (w == 5 || value != 0) {
                    return Err("HRTIM period or comparison out of range");
                }
                u.regs[w] = value;
            }
            6 => u.regs[w] = v & 255,
            12 | 13 if i != 0 => {}
            14 if i != 0 => {
                let old = u.regs[14];
                let mut lock = old & 0xc000c000;
                if lock != 0 {
                    lock |= 0x1c00;
                }
                for shift in [0, 16] {
                    if old & (0x8000 << shift) != 0 {
                        lock |= 0x1ff << shift;
                    }
                    if old & (0x4000 << shift) != 0 {
                        lock |= 0x200 << shift;
                    }
                }
                let dt = old & lock | v & !lock & 0xc3ff_dfff;
                if dt != 0 && dt >> 10 & 7 < 3 {
                    return Err("HRTIM reserved dead time prescaler");
                }
                u.regs[14] = dt;
            }
            22 if i != 0 => {
                if u.regs[25] & 0x0040_0040 != 0 && u.regs[22] != v {
                    return Err("HRTIM live chopper change");
                }
                u.regs[22] = v & 0x7ff;
            }
            26 if i != 0 => {
                if u.regs[26] >> 31 == 0 {
                    u.regs[26] = v & 0x8000001f;
                    self.apply_faults();
                }
            }
            25 if i != 0 => {
                let chopper = 0x0040_0040;
                if v & chopper != 0 && (u.regs[22] & 0x70 != 0 || v & 256 != 0) {
                    return Err("HRTIM chopper carrier or complementary dead time");
                }
                for ch in 0..2 {
                    if (u.regs[25] ^ v) & (64 << (16 * ch)) != 0 {
                        if self.outputs & (1 << (2 * (i - 1) + ch)) != 0 {
                            return Err("HRTIM live chopper enable");
                        }
                        u.start_until[ch] = 0;
                    }
                }
                if (u.regs[25] ^ v) & 0x00300030 != 0
                    && (enabled & (1 << i) != 0 || self.faulted & (3 << (2 * i - 2)) != 0)
                {
                    return Err("HRTIM live fault state change");
                }
                if self.bm.running && (u.regs[25] ^ v) & 0x40004 != 0 {
                    return Err("HRTIM live burst idle mode");
                }
                if self.bm.read(0x3a0) & 1 != 0 && v & 256 != 0 && v & 0x40004 != 0 {
                    return Err("HRTIM burst with complementary dead time");
                }
                if v & !0x007e017e != 0 {
                    return Err("HRTIM output control");
                }
                if (u.regs[25] ^ v) & 256 != 0 && enabled & (1 << i) != 0 {
                    return Err("HRTIM live dead time enable");
                }
                u.regs[25] = v;
                self.apply_faults();
            }
            15..=18 if i != 0 => {
                if enabled & (1 << i) != 0
                    && (0..10)
                        .any(|ev| v & (1 << (21 + ev)) != 0 && self.external.cfg(ev) & 24 == 0)
                {
                    return Err("HRTIM level-sensitive external output");
                }
                if v & 2 != 0 {
                    return Err("HRTIM output event source");
                }
                u.regs[w] = v & !1;
                if v & 1 != 0 {
                    if !self.bm.idle {
                        self.bm.waiting &= !(1 << (2 * (i - 1) + (w - 15) / 2));
                    }
                    let flag = u.output((w - 15) / 2, w % 2 != 0, self.anchor, self.clock);
                    u.regs[1] |= flag;
                }
            }
            19 | 20 if i != 0 => {
                if enabled & (1 << i) != 0 {
                    return Err("HRTIM live event filter change");
                }
                u.regs[w] = v & 0x1f7df7df;
            }
            23 | 24 if i != 0 => {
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
