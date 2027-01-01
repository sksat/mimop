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
}
impl Trace {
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
            0xe0000e80 if w.is_none_or(|v| v & !0x7f0019 == 0) => {
                let v = register(&mut t.tcr, w, !0)?;
                Some(v | u32::from(t.due.is_some()) << 23)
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
