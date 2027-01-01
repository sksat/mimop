//! RM0433 §§37.3.7–8. Condition each pad once, then qualify it separately in A–E.
use super::*;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Events {
    pub regs: [u32; 3],
    pub filters: [inputs::Filter; 10],
    pending: [u32; 5],
    masks: [u32; 5],
    pub delayed: std::collections::VecDeque<(u64, [u32; 5])>,
}

impl Events {
    pub(super) fn cfg(&self, i: usize) -> u32 {
        self.regs[i / 5] >> (6 * (i % 5)) & 63
    }
    pub(super) fn write(&mut self, index: usize, v: u32, enabled: u32) -> Result<(), &'static str> {
        let v = v & [0x3fffffff, 0x1f7df7df, 0xcf3cf3cf][index];
        if self.regs[index] == v {
            return Ok(());
        }
        if enabled & 62 != 0 {
            return Err("HRTIM live external event change");
        }
        if index < 2 {
            for i in 0..5 {
                let src = v >> (6 * i) & 3;
                // Table 313 connects the time-triggered FDCAN1 to events 8 to 10.
                let can = src == 2 && index == 1 && i >= 2;
                if src == 2 && !can || src == 3 && (index == 0 || i == 0) || src == 1 && i == 3 {
                    return Err("HRTIM internal event source");
                }
            }
        }
        for i in 0..5 {
            if (self.regs[index] ^ v) >> (6 * i) & 3 != 0 && index < 2 {
                self.filters[5 * index + i] = Default::default();
            }
        }
        self.regs[index] = v;
        Ok(())
    }
    pub(super) fn sample(&mut self, i: usize, at: u64, clock: u64, pad: Option<bool>) -> u32 {
        let Some(raw) = pad.filter(|_| self.cfg(i) & 3 == 0) else {
            if self.cfg(i) & 3 == 0 {
                self.filters[i] = Default::default();
            }
            return 0;
        };
        self.edge(i, at, clock, raw)
    }
    fn edge(&mut self, i: usize, at: u64, clock: u64, raw: bool) -> u32 {
        let cfg = self.cfg(i);
        let f = &mut self.filters[i];
        let code = if i < 5 {
            0
        } else {
            self.regs[2] >> (6 * (i - 5)) & 15
        };
        if !f.sample(at, clock, self.regs[2] >> 30, code, raw) {
            return 0;
        }
        let hit = match cfg >> 3 & 3 {
            0 => raw == (cfg & 4 == 0),
            1 => raw,
            2 => !raw,
            _ => true,
        };
        u32::from(hit) << i
    }
    pub(super) fn due(&mut self, at: u64, clock: u64) -> u32 {
        let mut edges = 0;
        for i in 5..10 {
            if self.filters[i].next == Some(at) {
                edges |= self.edge(i, at, clock, self.filters[i].raw);
            }
        }
        edges
    }
}

// RM0433 tables 314–315. A zero compare number denotes the source's second output.
const BLANK: [[(usize, usize); 8]; 5] = [
    [
        (2, 1),
        (2, 4),
        (2, 0),
        (3, 1),
        (3, 4),
        (3, 0),
        (4, 1),
        (5, 2),
    ],
    [
        (1, 1),
        (1, 4),
        (1, 0),
        (3, 1),
        (3, 2),
        (3, 0),
        (4, 2),
        (5, 1),
    ],
    [
        (1, 2),
        (2, 1),
        (2, 4),
        (2, 0),
        (4, 1),
        (4, 4),
        (4, 0),
        (5, 4),
    ],
    [
        (1, 1),
        (2, 2),
        (3, 1),
        (3, 2),
        (3, 0),
        (5, 1),
        (5, 4),
        (5, 0),
    ],
    [
        (1, 2),
        (2, 1),
        (3, 1),
        (3, 4),
        (3, 0),
        (4, 1),
        (4, 4),
        (4, 0),
    ],
];

impl Hrtim {
    pub(crate) fn events_used(&self) -> bool {
        self.bm.triggers & 0x78000000 != 0
            || self.external.regs[1] != 0
            || self.adc.iter().any(|v| v & 0x3e0 != 0)
            || self.units[1..].iter().any(|u| {
                u.regs[15..19].iter().any(|v| v & 0x7fe00000 != 0)
                    || (u.regs[23] | u.regs[24]) & 0xffc != 0
            })
    }

    pub(crate) fn event_inputs(&mut self, pads: [Option<bool>; 10]) {
        let mut edges = 0;
        for (i, pad) in pads.into_iter().enumerate() {
            edges |= self.external.sample(i, self.anchor, self.clock, pad);
        }
        if edges != 0 {
            self.dispatch([0; 6], edges);
        }
    }

    /// A pulse on the input that `source` selects.
    pub(crate) fn internal_events(&mut self, source: u32, pulses: [bool; 10]) {
        for (i, _) in pulses.into_iter().enumerate().filter(|p| p.1) {
            if self.external.cfg(i) & 3 != source {
                continue;
            }
            for level in [true, false] {
                let edges = self.external.edge(i, self.anchor, self.clock, level);
                if edges != 0 {
                    self.dispatch([0; 6], edges);
                }
            }
        }
    }

    fn blocked(&self, j: usize, mode: usize) -> bool {
        let (source, cmp) = match mode {
            1..=4 => (j + 1, mode),
            5..=12 => BLANK[j][mode - 5],
            13 | 14 => (j + 1, mode - 11),
            15 => ([2, 1, 4, 3, 4][j], 2),
            _ => return false,
        };
        let r = &self.units[source].regs;
        if cmp == 0 {
            r[1] & (1 << 21) == 0
        } else {
            r[4] < r[CMP[cmp - 1]]
        }
    }

    pub(super) fn start_events(&mut self, changed: u32) -> Result<(), &'static str> {
        for j in 0..5 {
            if changed & (2 << j) == 0 {
                continue;
            }
            let r = &self.units[j + 1].regs;
            self.external.pending[j] = 0;
            self.external.masks[j] = 0;
            for (_, outputs) in &mut self.external.delayed {
                outputs[j] = 0;
            }
            if self.units[0].regs[0] & (1 << (17 + j)) == 0 {
                continue;
            }
            for i in 0..10 {
                let mode = (r[19 + i / 5] >> (6 * (i % 5) + 1) & 15) as usize;
                if self.blocked(j, mode) {
                    self.external.masks[j] |= 1 << i;
                }
                if self.external.cfg(i) & 24 == 0
                    && r[15..19].iter().any(|v| v & (1 << (21 + i)) != 0)
                {
                    return Err("HRTIM level-sensitive external output");
                }
            }
        }
        Ok(())
    }

    pub(super) fn qualify(&mut self, edges: u32) -> ([u32; 5], [u32; 5]) {
        let mut outputs = [0; 5];
        let mut captures = [0; 5];
        let mut later = [0; 5];
        for (i, mask) in self.adc.iter().enumerate() {
            if mask & ((edges >> (5 * (i % 2)) & 31) << 5) != 0 {
                self.pulses |= 1 << i;
            }
        }
        while self
            .external
            .delayed
            .front()
            .is_some_and(|x| x.0 <= self.anchor)
        {
            let (_, bits) = self.external.delayed.pop_front().unwrap();
            for j in 0..5 {
                outputs[j] |= bits[j];
            }
        }
        for j in 0..5 {
            if self.units[0].regs[0] & (1 << (17 + j)) == 0 {
                continue;
            }
            let r = &self.units[j + 1].regs;
            let out = (r[15] | r[16] | r[17] | r[18]) >> 21;
            let used = (out | (r[23] | r[24]) >> 2) & 1023 | [64, 0, 0, 128, 0][j];
            for i in 0..10 {
                let bit = 1 << i;
                if used & bit == 0 {
                    continue;
                }
                let cfg = r[19 + i / 5] >> (6 * (i % 5)) & 31;
                let fast = self.external.cfg(i) & 32 != 0;
                let latch = cfg & 1 != 0;
                let mode = (cfg >> 1) as usize;
                let inside = self.blocked(j, mode);
                let was = self.external.masks[j] & bit != 0;
                let pending = self.external.pending[j] & bit != 0;
                let hit = edges & bit != 0;
                let mut fire = hit;
                if inside {
                    self.external.masks[j] |= bit;
                    if hit {
                        self.external.pending[j] |= bit;
                    }
                    fire = hit && mode >= 13 && !latch;
                } else if mode != 0 {
                    self.external.masks[j] &= !bit;
                    self.external.pending[j] &= !bit;
                    fire = if mode < 13 {
                        hit || pending && latch
                    } else {
                        was && if latch { pending } else { !pending && !fast }
                    };
                }
                if !fire {
                    continue;
                }
                captures[j] |= bit << 2;
                if fast {
                    outputs[j] |= bit << 21;
                } else if out & bit != 0 {
                    later[j] |= bit << 21;
                }
            }
        }
        if later != [0; 5] && self.clock != 0 {
            // Table 313 gives 5–6 clocks. Align to the sampling edge then count five.
            let due = self
                .anchor
                .div_ceil(self.clock)
                .saturating_add(5)
                .saturating_mul(self.clock);
            self.external.delayed.push_back((due, later));
        }
        (outputs, captures)
    }
}

// RM0433 §37.3.18. ADC taps precede local filters, even with TxCEN clear.
#[test]
fn adc_trigger_pairs_see_opposite_halves() {
    let mut h = Hrtim::default();
    for i in 0..4 {
        h.write(0x3bc + 4 * i, 32).unwrap();
    }
    let mut pads = [Some(false); 10];
    for (pin, want) in [(0, 5), (5, 10), (9, 0)] {
        pads[pin] = Some(true);
        h.event_inputs(pads);
        assert_eq!(std::mem::take(&mut h.pulses), want);
    }
}
