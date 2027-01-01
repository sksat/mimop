use super::*;
use std::collections::VecDeque;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Trace {
    pub ter: u32,
    pub tcr: u32,
    acpr: u32,
    protocol: u32,
    fifo: VecDeque<u8>,
    bit: u8,
    pub due: Option<u64>,
    output: Vec<u8>,
    pub sync_due: Option<u64>,
    local: u64,
    global: Option<u64>,
}
impl Trace {
    fn variable(&mut self, mut x: u64) {
        while x >= 128 {
            self.fifo.push_back(x as u8 | 128);
            x >>= 7;
        }
        self.fifo.push_back(x as u8);
    }
    // DDI0553B.n B13.1.3. Use the virtual 64 MHz clock for both counters.
    fn time(&mut self, now: u64, idle: bool) {
        let mode = self.tcr >> 10 & 3;
        let shift = if mode == 1 { 7 } else { 13 };
        if mode != 0
            && self.global.is_none_or(|last| {
                if mode == 3 {
                    idle
                } else {
                    last >> shift != now >> shift
                }
            })
        {
            let full = self.global.is_none_or(|last| last >> 26 != now >> 26);
            self.global = Some(now);
            self.fifo.push_back(0x94);
            self.variable((now & 0x3ffffff) | (u64::from(full) << 27));
            if full {
                self.fifo.push_back(0xb4);
                for i in 0..5 {
                    self.fifo.push_back((now >> (26 + 7 * i)) as u8 | 128);
                }
                self.fifo.push_back((now >> 61) as u8);
            }
        }
        if self.tcr & 2 != 0 {
            let elapsed = (now - self.local) >> (2 * (self.tcr >> 8 & 3));
            if elapsed != 0 {
                self.local = now;
                if elapsed >= 1 << 28 {
                    self.fifo.push_back(0x70);
                }
                if elapsed <= 6 {
                    self.fifo.push_back((elapsed << 4) as u8);
                } else {
                    self.fifo.push_back(0xc0);
                    self.variable(elapsed & 0xfffffff);
                }
            }
        }
    }
    pub fn high(&self) -> bool {
        self.fifo.front().is_none_or(|b| match self.bit {
            0 => false,
            1..=8 => b & (1 << (self.bit - 1)) != 0,
            _ => true,
        })
    }
}
impl Bus {
    pub fn take_swo(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.trace.output)
    }
    pub(super) fn swo_advance(&mut self) {
        let t = &mut self.trace;
        t.bit += 1;
        if t.bit == 10 {
            t.output.push(t.fifo.pop_front().unwrap());
            t.bit = 0;
        }
        t.due = (!t.fifo.is_empty())
            .then(|| self.now + ((u64::from(t.acpr) + 1) << (1 + (self.clock.trace & 3))));
        self.resolve();
        self.schedule();
    }
    pub(super) fn packet(&mut self, header: u8, width: AccessWidth, v: u32) {
        let t = &mut self.trace;
        if self.debugctrl as u8 == 0 || t.tcr & 1 == 0 || self.clock.trace >> 16 == 0 {
            return;
        }
        if self.clock.trace >> 16 != 1 || t.protocol != 2 {
            self.failure = Some("SWO requires TPIU NRZ".into());
            return;
        }
        let n = match width {
            AccessWidth::Byte => 1,
            AccessWidth::HalfWord => 2,
            AccessWidth::Word => 4,
        };
        t.fifo.push_back(header | n.min(3) as u8);
        t.fifo.extend(&v.to_le_bytes()[..n]);
        t.time(self.now, t.due.is_none());
        self.start_swo();
    }
    pub(crate) fn update_trace_sync(&mut self, scs: &mut mimop_cortex_m::v7m::scs::Scs<Chip>) {
        if self.trace.tcr & 0xc04 == 0 && self.trace.sync_due.is_none() {
            return;
        }
        let ctrl = scs.read_at(0xe0001000, self.now).unwrap();
        let tap = (ctrl >> 10) & 3;
        let due = if self.trace.tcr & 1 != 0
            && self.trace.tcr & 0xc04 != 0
            && tap != 0
            && ctrl & 1 != 0
            && scs.read_at(0xe000edfc, self.now).unwrap() & (1 << 24) != 0
        {
            let period = 1u64 << (22 + 2 * tap);
            let cycle = scs.read_at(0xe0001004, self.now).unwrap();
            self.now.checked_add(period - u64::from(cycle) % period)
        } else {
            None
        };
        if due != self.trace.sync_due {
            self.trace.sync_due = due;
            self.schedule();
        }
    }
    pub(super) fn trace_sync(&mut self) {
        self.trace.global = None;
        if self.trace.tcr & 5 == 5
            && self.debugctrl as u8 != 0
            && self.clock.trace >> 16 == 1
            && self.trace.protocol == 2
        {
            self.trace.fifo.extend([0, 0, 0, 0, 0, 128]);
            self.start_swo();
        }
    }
    fn start_swo(&mut self) {
        let t = &mut self.trace;
        if t.due.is_none() {
            t.due = Some(self.now + ((u64::from(t.acpr) + 1) << (1 + (self.clock.trace & 3))));
            self.resolve();
            self.schedule();
        }
    }
    pub(super) fn trace_reg(&mut self, a: u32, w: Option<u32>) -> Option<u32> {
        let t = &mut self.trace;
        match a {
            0xe0000e00 => register(&mut t.ter, w, !0),
            0xe0000e40 if w.is_none_or(|v| v == 0) => Some(0),
            0xe0000e80 if w.is_none_or(|v| v & !0xff0f1f == 0 && v & 0x12 != 0x12) => {
                let old = t.tcr;
                if let Some(v) = w {
                    t.tcr = v & 0x7f0f1f;
                    if t.tcr & 3 == 3 && old & 3 != 3 {
                        t.local = self.now;
                    }
                    if t.tcr & 0xc01 != old & 0xc01 {
                        t.global = None;
                    }
                    if t.tcr & 5 == 5 && old & 5 != 5 {
                        self.trace_sync();
                    }
                }
                Some(self.trace.tcr | u32::from(self.trace.due.is_some()) << 23)
            }
            0xe0000fb0 if w == Some(0xc5acce55) => Some(0),
            0xe0000fb4 => Some(0),
            0xe0040010 => register(&mut t.acpr, w, 8191),
            0xe00400f0 if w.is_none_or(|v| v == 2) => register(&mut t.protocol, w, 2),
            0xe0040304 if w.is_none_or(|v| v == 0 || v == 0x100) => Some(0x100),
            0xe0040004 if w.is_none_or(|v| v == 1) => Some(1),
            _ => None,
        }
    }
}
