//! Use Timer1's WGM numbering internally for all three counters.

#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Wave {
    active: Option<[u16; 2]>,
    down: bool,
    pub(super) inhibit: bool,
    pub(super) output: u8,
    pub(crate) held: bool,
    samples: u8,
}

#[derive(Clone, Copy)]
pub(crate) struct Mode(pub u8);

impl Mode {
    pub fn pwm(self) -> bool {
        !matches!(self.0, 0 | 4 | 12 | 13)
    }
    fn dual(self) -> bool {
        matches!(self.0,1..=3|8..=11)
    }
    fn icr(self) -> bool {
        matches!(self.0, 8 | 10 | 12 | 14)
    }
    pub fn mask_ocr(self, v: u16) -> u16 {
        match self.0 {
            1..=3 | 5..=7 => v & self.top(u16::MAX, 0, 0),
            _ => v,
        }
    }
    fn top(self, max: u16, a: u16, icr: u16) -> u16 {
        match self.0 {
            1 | 5 => 255,
            2 | 6 => 511,
            3 | 7 => 1023,
            4 | 9 | 11 | 15 => a,
            8 | 10 | 12 | 14 => icr,
            _ => max,
        }
    }
    pub fn connected(self, com: u8) -> u8 {
        let a = com >> 6;
        let b = com >> 4 & 3;
        u8::from(a >= 2 || a == 1 && (!self.pwm() || matches!(self.0, 9 | 11 | 14 | 15)))
            | (u8::from(b >= 2 || b == 1 && !self.pwm()) << 1)
    }
}

impl Wave {
    pub fn configure(&mut self, m: Mode, com: u8, force: u8) {
        if m.0 == 13 {
            eprintln!("warning: reserved timer waveform mode");
        }
        if !m.dual() {
            self.down = false;
        }
        if !m.pwm() {
            self.active = None;
            for i in 0..2 {
                if force & (128 >> i) != 0 {
                    self.action(i, com >> (6 - i * 2) & 3, false);
                }
            }
        } else if com & 48 == 16 {
            eprintln!("warning: reserved PWM channel B toggle disconnected");
        }
    }
    pub fn buffer(&mut self, m: Mode, old: [u16; 2]) {
        if m.pwm() {
            self.active.get_or_insert(old);
        }
    }
    // §17.2 requires a stable pad before selecting an external clock.
    pub fn prime(&mut self, level: bool) {
        self.samples = if level { 15 } else { 0 };
    }
    pub fn unstable(&self, level: bool) -> bool {
        self.samples & 7 != if level { 7 } else { 0 }
    }
    pub fn sample(&mut self, level: bool, cs: u8) -> bool {
        if self.samples & 1 != u8::from(level) && matches!(self.samples & 3, 1 | 2) {
            eprintln!("warning: T0/T1 half-period must exceed one I/O cycle");
        }
        self.samples = (self.samples << 1 | u8::from(level)) & 15;
        let pair = self.samples >> 2;
        !self.held && ((cs == 7 && pair == 1) || (cs == 6 && pair == 2))
    }
    fn action(&mut self, i: u8, com: u8, set: bool) {
        let bit = 1 << i;
        match com {
            1 => self.output ^= bit,
            2 | 3 if set == (com == 2) => self.output |= bit,
            2 | 3 => self.output &= !bit,
            _ => {}
        }
    }
    // Stop at a slope change or a comparator strobe. Between these events
    // only TCNT changes, including after a write that missed TOP.
    pub fn distance(&self, m: Mode, max: u16, c: u16, ocr: [u16; 2], icr: u16, needed: u8) -> u64 {
        let ab = self.active.unwrap_or(ocr);
        let top = m.top(max, ab[0], icr);
        let c = c as u64;
        let limit = if c > top as u64 { max } else { top } as u64;
        let mut d = u64::MAX;
        if m.dual() {
            d = if self.down {
                c.max(1)
            } else {
                (limit - c).max(1)
            };
        } else if m.pwm()
            || self.inhibit
            || needed & 1 != 0 && limit == max as u64
            || needed & 32 != 0 && m.icr()
        {
            d = limit - c + 1;
        }
        for (i, v) in ab.into_iter().enumerate() {
            if needed & (2 << i) == 0 {
                continue;
            }
            let v = v as u64;
            if self.down && m.dual() {
                if v <= c {
                    d = d.min(c - v + 1);
                }
            } else if v >= c && v <= limit {
                d = d.min(v - c + 1);
            } else if v <= top as u64 {
                d = d.min(limit - c + 2 + v);
            }
        }
        if self.inhibit || m.pwm() && c == 0 || m.dual() && c == top as u64 {
            1
        } else {
            d
        }
    }
    pub fn advance(
        &mut self,
        m: Mode,
        max: u16,
        mut c: u16,
        ocr: [u16; 2],
        icr: u16,
        com: u8,
        flags: &mut u8,
        mut n: u64,
    ) -> u16 {
        if !m.dual() {
            self.down = false;
        }
        while n != 0 {
            // At BOTTOM two complete periods reproduce the OC latch even
            // for toggle mode. Keep one pair to establish sticky flags.
            if n > 8 && c == 0 && !self.inhibit && self.active.is_none() && !self.down {
                let top = u64::from(m.top(max, ocr[0], icr));
                let pair = if m.dual() && top != 0 {
                    4 * top
                } else {
                    2 * (top + 1)
                };
                if n >= 2 * pair {
                    n = pair + n % pair;
                }
            }
            if n > 1 {
                let skip = n.min(self.distance(m, max, c, ocr, icr, 39) - 1);
                c = if self.down {
                    c.wrapping_sub(skip as u16)
                } else {
                    c.wrapping_add(skip as u16)
                };
                n -= skip;
                if n == 0 {
                    break;
                }
            }
            n -= 1;
            let dual = m.dual();
            let fast = m.pwm() && !dual;
            let at_bottom = fast || matches!(m.0, 8 | 9);
            if c == 0 && at_bottom {
                self.active = None;
            }
            let ab = self.active.unwrap_or(ocr);
            let top = m.top(max, ab[0], icr);
            let allow = !std::mem::take(&mut self.inhibit);
            let hit = c == top && (allow || !matches!(m.0, 4 | 9 | 11 | 15));
            let wrap = !self.down && (hit || c == max);
            if hit && m.icr() {
                *flags |= 32;
            }
            if dual && hit && !at_bottom {
                self.active = None;
            }
            let connected = m.connected(com);
            for (i, v) in ab.into_iter().enumerate() {
                let matched = allow && c == v;
                if matched {
                    *flags |= 2 << i;
                }
                if connected & (1 << i) == 0 {
                    continue;
                }
                let code = com >> (6 - 2 * i) & 3;
                if code == 1 || !m.pwm() {
                    if matched {
                        self.action(i as u8, code, false);
                    }
                } else if fast {
                    if wrap || matched {
                        self.action(i as u8, code, wrap);
                    }
                } else if hit && !at_bottom {
                    // Re-establish the up-counting level if the previous
                    // duty was 100% or a counter write skipped the match.
                    self.action(i as u8, code, ocr[i] >= m.top(max, ocr[0], icr));
                } else if matched || c == 0 && v != 0 {
                    self.action(i as u8, code, v != 0 && (self.down || v >= top || c == 0));
                }
            }
            if dual {
                if c == 0 {
                    self.down = false;
                }
                if hit && !self.down && c != 0 {
                    self.down = true;
                }
                c = if self.down {
                    c - 1
                } else if wrap {
                    0
                } else {
                    c + 1
                };
                if c == 0 {
                    *flags |= 1;
                    self.down = false;
                }
                if c == top && !self.down {
                    self.down = c != 0;
                }
            } else {
                if wrap && (fast || c == max) {
                    *flags |= 1;
                }
                c = if wrap { 0 } else { c + 1 };
            }
            if at_bottom && c == 0 {
                self.active = None;
            }
        }
        c
    }
}
