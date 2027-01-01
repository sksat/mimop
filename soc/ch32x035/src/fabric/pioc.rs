//! WCH PIOC §§3–5 and CHRISC8B §§2–4.2. The PIOC specializations take precedence.
use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Pioc {
    pub(super) reset: bool,
    pc: u16,
    acc: u8,
    stack: Vec<u16>,
    sfr: [u8; 32],
    data: [u8; 32],
    previous: u8,
    prescaler: u16,
    codec_phase: u8,
    codec_active: bool,
    codec_one: bool,
    codec_start: bool,
    decoded: bool,
    timer_high: bool,
    sleeping: bool,
    stall: bool,
    edges: u8,
    pc_write: Option<u8>,
}
impl Pioc {
    pub(super) fn running(&self) -> bool {
        self.sfr[28] & 3 == 1 && !self.reset
    }
    pub(super) fn irq(&self) -> bool {
        self.sfr[28] & 128 != 0
    }
    pub(super) fn system_reset(&mut self) {
        self.reset_core();
        self.sfr[28] = 0;
    }
    pub(super) fn host_limit(&self) -> usize {
        if self.sfr[28] & 1 != 0 {
            0x4000
        } else {
            0x5000
        }
    }
    fn reset_core(&mut self) {
        let mut fresh = Self::default();
        fresh.sfr[3] = self.sfr[3] & 10;
        fresh.sfr[28] = self.sfr[28] & 31;
        fresh.sfr[4] = self.sfr[4];
        *self = fresh;
    }
    fn address(&self, r: u8) -> Result<u8, String> {
        if r >= 2 {
            return Ok(r);
        }
        let addr = self.sfr[if r == 0 { 4 } else { 9 }];
        if addr < 2 {
            return Err("recursive PIOC indirect access".into());
        }
        Ok(addr)
    }
    fn read(&self, reg: u8, input: u8) -> Result<u8, String> {
        let reg = self.address(reg)?;
        Ok(match reg {
            2 => self.pc as u8,
            3 => self.sfr[3] | (u8::from(!self.stack.is_empty()) << 4),
            12 => self.sfr[12] | (self.codec_phase >> 3) | (u8::from(self.tail()) << 4),
            4..=10 | 28..=31 => self.sfr[reg as usize],
            11 => {
                let out = self.sfr[11];
                out | (u8::from(self.decoded) << 6)
                    | ((input ^ out) << 2)
                    | (input << 4)
                    | (((input ^ (input >> 1)) & 1) << 7)
            }
            r @ 32..=63 => self.data[usize::from(r - 32)],
            _ => return Err(format!("unsupported PIOC read {reg:#x}")),
        })
    }
    fn operand(&mut self, reg: u8, input: u8) -> Result<u8, String> {
        let value = self.read(reg, input)?;
        if self.address(reg)? == 30 {
            self.sfr[28] &= !32;
        }
        Ok(value)
    }
    fn write(&mut self, reg: u8, v: u8) -> Result<(), String> {
        let reg = self.address(reg)?;
        match reg {
            3 if v & !63 == 0 => self.sfr[3] = v & 0x2f,
            2 => self.pc_write = Some(v),
            4 | 5 | 7 | 9 => self.sfr[reg as usize] = v,
            6 => {
                self.sfr[6] = v;
                self.prescaler = 0;
            }
            8 => {
                self.edges = 0;
                if (self.sfr[8] ^ v) & 127 != 0 {
                    self.codec_phase = 0;
                    self.codec_active = false;
                }
                self.sfr[8] = v;
            }
            12 => self.sfr[12] = v & 0xe0,
            10 => self.sfr[10] = v,
            11 => self.sfr[11] = v & 3,
            28 => self.sfr[28] = (self.sfr[28] & 127) | (v & 128),
            29 => {
                self.sfr[29] = v;
                self.sfr[28] |= 0x40;
            }
            31 => self.sfr[31] = v,
            r @ 32..=63 => self.data[usize::from(r - 32)] = v,
            _ => return Err(format!("unsupported PIOC write {reg:#x}={v:#x}")),
        }
        Ok(())
    }
    fn timer(&mut self, waiting: bool) -> bool {
        let control = self.sfr[6];
        if control & 32 == 0 && !waiting {
            return false;
        }
        self.prescaler += 1;
        if self.prescaler < [1024, 256, 64, 16, 8, 4, 2, 1][usize::from(control & 7)] {
            return false;
        }
        self.prescaler = 0;
        self.sfr[5] = self.sfr[5].wrapping_add(1);
        let overflow = self.sfr[5] == 0;
        if overflow && control & 8 == 0 {
            self.sfr[5] = self.sfr[7];
        }
        if self.sfr[5] == 255 && control & 8 == 0 {
            self.timer_high = !self.timer_high;
        }
        overflow
    }
    fn output(&self) -> u8 {
        if self.sfr[6] & 16 == 0 {
            return self.sfr[11];
        }
        let high = if self.sfr[6] & 8 != 0 {
            self.sfr[5] > self.sfr[7]
        } else {
            self.timer_high
        };
        self.sfr[11] & 2 | u8::from(high)
    }
    fn tail(&self) -> bool {
        let period = u16::from(self.sfr[8] & 127) + 1;
        period <= 4 || u16::from(self.codec_phase) * 4 >= period * 3
    }
    fn codec(&mut self, input: u8) {
        let period = u16::from(self.sfr[8] & 127) + 1;
        if period <= 4 {
            return;
        }
        if self.codec_active {
            self.codec_phase = ((u16::from(self.codec_phase) + 1) % period) as u8;
        }
        self.codec_active = true;
        let phase = u16::from(self.codec_phase);
        let level = input & 1 != 0;
        if phase == 0 {
            self.codec_one = self.sfr[8] & 128 != 0;
            self.codec_start = level;
        }
        let manchester = self.sfr[12] & 64 != 0;
        if self.sfr[12] & 128 != 0 {
            let high = if manchester {
                self.codec_one && phase < period / 2
            } else {
                phase * 4 < period * if self.codec_one { 3 } else { 1 }
            };
            self.sfr[11] = self.sfr[11] & 2 | u8::from(high);
        } else if phase == period / 2 {
            self.decoded = level ^ (manchester && self.codec_start);
        }
    }
    fn flags(&mut self, value: u8, carry: Option<bool>) {
        self.sfr[3] = (self.sfr[3] & !4) | (u8::from(value == 0) << 2);
        if let Some(c) = carry {
            self.sfr[3] = (self.sfr[3] & !1) | u8::from(c);
        }
    }
    fn step(&mut self, ram: &[u8], input: u8) -> Result<(), String> {
        let prev = std::mem::replace(&mut self.previous, input);
        let changed = prev ^ input;
        if changed & (self.sfr[6] >> 6) != 0 {
            self.sfr[28] |= 128;
            self.sleeping = false;
        }
        if self.sleeping {
            return Ok(());
        }
        if changed & 1 != 0 {
            self.edges |= 1 << (input & 1);
        }
        let input = if self.sfr[12] & 32 != 0 { prev } else { input };
        self.timer(false);
        self.codec(input);
        if std::mem::take(&mut self.stall) {
            return Ok(());
        }
        // Word zero is reserved by the eMCU (PIOC §3.2).
        self.pc = self.pc.max(1);
        let i = 0x4000 + 2 * usize::from(self.pc);
        let bytes = ram.get(i..i + 2).ok_or("PIOC PC outside 2K words")?;
        let op = u16::from_le_bytes([bytes[0], bytes[1]]);
        let r = op as u8;
        let bit = 1u8 << ((op >> 8) & 7);
        let mut next = self.pc + 1;
        match op {
            0..=3 => {}
            4..=7 => {
                self.acc = 0;
                self.flags(0, None);
            }
            8..=11 => return Err("PIOC CLRWDT: no separate PIOC watchdog".into()),
            12..=15 => self.sleeping = true,
            0x19..=0x1b => {
                return Err(format!(
                    "PIOC RCODE selector {} unsupported on single-ROM PIOC",
                    op & 3
                ));
            }
            0x18 => {
                self.stall = true;
                let addr = usize::from(u16::from_le_bytes([self.sfr[4], self.acc & 7]));
                let i = 0x4000 + 2 * addr;
                let word = ram.get(i..i + 2).ok_or("PIOC code read outside 2K words")?;
                self.acc = word[0];
                self.sfr[4] = word[1];
            }
            0x1c..=0x1f => {
                let b = match op {
                    0x1c => self.sfr[3] ^ input,
                    0x1d => u8::from(self.decoded),
                    0x1e => input,
                    _ => input >> 1,
                };
                self.sfr[3] = self.sfr[3] & !1 | b & 1;
            }
            0x10..=0x17 => {
                let ready = match op {
                    0x10 => self.sfr[28] & 64 == 0,
                    0x11 => self.tail(),
                    0x12 | 0x13 => {
                        let mask = 1 << (op & 1);
                        let latched = self.edges & mask != 0;
                        self.edges &= !mask;
                        latched
                    }
                    0x14 => self.sfr[28] & 32 != 0,
                    0x15 => (self.sfr[11] ^ input) & 2 != 0,
                    0x16 => (self.sfr[11] ^ input) & 1 == 0,
                    _ => (self.sfr[11] ^ input) & 1 != 0,
                };
                let timeout = self.sfr[3] & 32 != 0 && self.sfr[6] & 32 == 0;
                if ready && timeout {
                    self.sfr[5] = self.sfr[7];
                    self.prescaler = 0;
                } else if !ready {
                    if timeout && self.timer(true) {
                        self.reset_core();
                        self.pc = 1;
                        return Ok(());
                    }
                    next = self.pc;
                }
            }
            0x20..=0x23 | 0x28..=0x2b | 0x7000..=0x77ff => {
                if self.stack.len() >= 6 {
                    return Err("PIOC six-level stack full".into());
                }
                let value = match op {
                    0x20..=0x23 => u16::from_le_bytes([self.acc, self.sfr[3] & 5]),
                    0x28..=0x2b => u16::from(self.sfr[9]),
                    _ => {
                        let ret = next & 0x7ff;
                        self.stall = true;
                        next = op & 0x7ff;
                        ret
                    }
                };
                self.stack.push(value);
            }
            0x24..=0x27 | 0x2c..=0x3b | 0x2000..=0x21ff => {
                let value = self.stack.pop().ok_or("PIOC return stack empty")?;
                match op {
                    0x24..=0x27 => {
                        self.acc = value as u8;
                        self.sfr[3] = (self.sfr[3] & !5) | (value >> 8) as u8 & 5;
                    }
                    0x2c..=0x2f => self.sfr[9] = value as u8,
                    _ => {
                        self.stall = true;
                        next = value;
                        if op >= 0x2000 {
                            self.acc = r;
                        }
                        if op >= 0x2100 {
                            self.sfr[3] &= !4;
                        }
                        if (0x34..=0x37).contains(&op) {
                            self.sfr[3] |= 4;
                        }
                    }
                }
            }
            0x80..=0xff => {
                let port = r >> 3 & 3;
                let addr = if r & 32 == 0 { 4 } else { 31 };
                let mask = 1 << (r & 7);
                let value = self.read(addr, input)?;

                if r & 64 == 0 {
                    let (dest, b) = match port {
                        0 => (3, 1),
                        1 => (8, 128),
                        _ => (11, port - 1),
                    };
                    self.write(
                        dest,
                        (self.sfr[dest as usize] & !b) | if value & mask != 0 { b } else { 0 },
                    )?;
                } else {
                    let high = if port == 0 {
                        self.sfr[3] & 1 != 0
                    } else if port == 1 {
                        self.decoded
                    } else {
                        input & (port - 1) != 0
                    };

                    self.write(addr, (value & !mask) | if high { mask } else { 0 })?;
                }
            }
            0x100..=0x1ff => {
                self.write(r, 0)?;
                self.flags(0, None);
            }
            0x200..=0x2ff | 0x1200..=0x12ff => {
                let value = self.operand(r, input)?;
                if op & 4096 == 0 {
                    self.acc = value;
                } else {
                    self.write(r, value)?;
                }
                self.flags(value, None);
                if op == 0x201 {
                    self.sfr[9] = self.sfr[9].wrapping_add(1);
                }
            }
            0x1000..=0x10ff => {
                self.write(r, self.acc)?;
                if r == 1 {
                    self.sfr[9] = self.sfr[9].wrapping_add(1);
                }
            }
            0x0400..=0x0fff | 0x1400..=0x1fff => {
                let x = self.operand(r, input)?;
                let f = op >> 8 & 15;
                let carry = self.sfr[3] & 1;
                let (value, c) = match f {
                    4 | 6 => (x.wrapping_add(1), None),
                    5 | 7 => (x.wrapping_sub(1), None),
                    8 => (x.rotate_left(4), None),
                    9 => (x & self.acc, None),
                    10 => (x | self.acc, None),
                    11 => (x ^ self.acc, None),
                    12 => {
                        let (v, c) = x.overflowing_add(self.acc);
                        (v, Some(c))
                    }
                    13 => (x.wrapping_sub(self.acc), Some(x < self.acc)),
                    14 => (x << 1 | carry, Some(x & 128 != 0)),
                    _ => (x >> 1 | carry << 7, Some(x & 1 != 0)),
                };
                if op & 4096 != 0 {
                    self.write(r, value)?;
                } else {
                    self.acc = value;
                }
                if matches!(f, 6 | 7) {
                    next += u16::from(value == 0);
                } else if f >= 14 {
                    self.sfr[3] = (self.sfr[3] & !1) | u8::from(c.unwrap());
                } else if f != 8 {
                    self.flags(value, c);
                }
            }
            0x2200..=0x22ff => self.sfr[4] = r,
            0x2300..=0x23ff => self.write(10, r)?,
            0x2500..=0x25ff => self.write(11, r)?,
            0x2400..=0x24ff => self.sfr[9] = r,
            0x2600..=0x26ff => self.write(1, r)?,
            0x2700..=0x27ff => self.write(0, r)?,
            0x2c00..=0x2fff => {
                let (v, c) = if op & 256 == 0 {
                    self.acc.overflowing_add(r)
                } else {
                    r.overflowing_sub(self.acc)
                };
                self.flags(v, Some(c));
                if op & 512 == 0 {
                    self.acc = v;
                }
            }
            0x3000..=0x3fff => {
                let flag = if op & 2048 != 0 { 1 } else { 4 };
                if (self.sfr[3] & flag != 0) == (op & 1024 != 0) {
                    self.stall = true;
                    next = (self.pc & 0x400) | (op & 1023);
                }
            }
            0x2800..=0x28ff => self.acc = r,
            0x2900..=0x2bff => {
                self.acc = match op >> 8 {
                    0x29 => self.acc & r,
                    0x2a => self.acc | r,
                    _ => self.acc ^ r,
                };
                self.sfr[3] = (self.sfr[3] & !4) | (u8::from(self.acc == 0) << 2);
            }
            0x4000..=0x5fff => {
                let value = self.operand(r, input)?;
                match op >> 11 {
                    8 => self.write(r, value & !bit)?,
                    9 => self.write(r, value | bit)?,
                    10 => next += u16::from(value & bit == 0),
                    _ => next += u16::from(value & bit != 0),
                }
            }
            0x6000..=0x67ff => {
                self.stall = true;
                next = op & 0x7ff;
            }
            0x8000..=0xffff => {
                if self.acc == ((op >> 8) as u8 & 127) {
                    self.stall = true;
                    next = (self.pc & 0x700) | u16::from(r);
                }
            }
            _ => {
                return Err(format!(
                    "unsupported PIOC RISC8B {op:#06x} at {:#x}",
                    self.pc
                ));
            }
        }
        if let Some(low) = self.pc_write.take() {
            self.stall = true;
            next = self.pc & 0x700 | u16::from(low);
        }
        self.stall |= next != self.pc + 1 && !(0x10..=0x17).contains(&op);
        self.pc = next & 0x7ff;
        Ok(())
    }
}
impl Fabric {
    fn pioc_pins(&self) -> [usize; 2] {
        [if self.pcfr & 1 << 23 != 0 { 7 } else { 18 }, 19]
    }
    fn pioc_input(&self) -> u8 {
        let [a, b] = self.pioc_pins();
        u8::from(self.pads[2][a].high) | (u8::from(self.pads[2][b].high) << 1)
    }
    pub(super) fn pioc_pull_up(&self, pin: usize) -> bool {
        let enabled = self.pioc.sfr[28] & self.pioc.sfr[10] & 12;
        enabled != 0
            && self
                .pioc_pins()
                .iter()
                .enumerate()
                .any(|(i, &p)| p == pin && enabled & (4 << i) != 0)
    }
    pub(super) fn pioc_drives(&self, af: &mut [Option<bool>; 24]) -> Result<(), String> {
        let p = &self.pioc;
        let enabled = p.sfr[28] >> 2 & p.sfr[10];
        if enabled == 0 {
            return Ok(());
        }
        for (i, pin) in self.pioc_pins().into_iter().enumerate() {
            if enabled & 1 << i != 0 && af[pin].replace(p.output() & 1 << i != 0).is_some() {
                return Err("PIOC output conflict".into());
            }
        }
        Ok(())
    }
    pub(super) fn pioc_event(&mut self) -> Result<(), String> {
        let prev = [self.pioc.sfr[10], self.pioc.output()];
        self.pioc.step(&self.ram, self.pioc_input())?;
        if [self.pioc.sfr[10], self.pioc.output()] != prev {
            self.resolve()?;
        }
        Ok(())
    }
    pub(super) fn pioc_access(&mut self, r: u8, n: usize, w: Option<u32>) -> Result<u32, String> {
        if !matches!(n, 1 | 2 | 4) || !(r as usize).is_multiple_of(n) {
            return Err(format!("PIOC access +{r:#x}/{n}"));
        }
        let mut result = 0;
        for i in 0..n {
            result |= self.pioc_byte(r + i as u8, w.map(|word| word >> (8 * i)))? << (8 * i);
        }
        Ok(result)
    }
    fn pioc_byte(&mut self, r: u8, w: Option<u32>) -> Result<u32, String> {
        if self.pioc.reset {
            return Err("PIOC held in reset".into());
        }
        if let Some(v) = w {
            let v = v as u8;
            let p = &mut self.pioc;
            match r {
                28 => {
                    if v & 2 != 0 {
                        p.reset_core();
                    }
                    if v & 1 != 0 && p.sfr[28] & 1 == 0 {
                        p.sleeping = false;
                    }
                    p.sfr[28] = (p.sfr[28] & 0xe0) | (v & 31);
                    self.resolve()?;
                }
                29 => p.sfr[28] &= !0x80,
                30 => {
                    p.sfr[30] = v;
                    p.sfr[28] |= 32;
                }
                8 | 12 | 31..=63 => p.write(r, v)?,
                0..=7 | 9..=11 | 13..=15 => {}
                _ => return Err(format!("unsupported PIOC host write {r:#x}")),
            }
        }
        if r == 29 && w.is_none() {
            self.pioc.sfr[28] &= !64;
        }
        let p = &self.pioc;
        Ok(match r {
            0..=3 | 13..=15 => 0,
            // §5 defines the exchanged bits by name in TIMER_CTRL.
            6 => (p.sfr[6] & !48) | (p.sfr[3] & 2) << 3 | (p.sfr[3] & 8) << 2,
            _ => p.read(
                r,
                if p.sfr[12] & 32 != 0 {
                    p.previous
                } else {
                    self.pioc_input()
                },
            )?,
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // RM §22.1 and PIOC §5.5. A wait can time out with normal counting disabled.
    #[test]
    fn wait_timeout_and_reload() {
        let mut ram = vec![0; 20480];
        ram[0x4002..0x4006].copy_from_slice(&[0, 0, 0x14, 0]);
        let mut p = Pioc::default();
        for (r, v) in [(3, 32), (5, 254), (6, 7), (7, 250), (28, 0)] {
            p.write(r, v).unwrap();
        }
        p.step(&ram, 0).unwrap();
        assert_eq!(p.sfr[5], 254);
        p.step(&ram, 0).unwrap();
        assert_eq!(p.sfr[5], 255);
        let mut ready = p.clone();
        ready.sfr[28] |= 32;
        ready.step(&ram, 0).unwrap();
        assert_eq!((ready.pc, ready.sfr[5]), (3, 250));
        p.step(&ram, 0).unwrap();
        assert_eq!((p.pc, p.sfr[3]), (1, 0));
    }

    // RM §22.1 and PIOC §§3.2–5, 5.11. Sleep freezes Timer0 until an enabled transition.
    #[test]
    fn sleep_and_level_irq() {
        let mut ram = vec![0; 20480];
        ram[0x4000..0x4006].copy_from_slice(&[0xff, 0x00, 0x0f, 0, 0x42, 0x28]);
        let mut p = Pioc::default();
        p.write(6, 0xa7).unwrap();
        p.step(&ram, 0).unwrap();
        p.step(&ram, 1).unwrap();
        assert_eq!((p.acc, p.sfr[5], p.irq()), (0, 1, false));
        p.step(&ram, 3).unwrap();
        assert_eq!((p.acc, p.sfr[5], p.irq()), (0x42, 2, true));
    }

    // RM §22 and PIOC §§5.8–11. Timer output masks the latch without overwriting it.
    #[test]
    fn timer_output() {
        let mut p = Pioc::default();
        p.write(7, 254).unwrap();
        p.write(5, 254).unwrap();
        p.write(6, 0x37).unwrap();
        let samples: Vec<_> = (0..5)
            .map(|_| {
                p.timer(false);
                p.output()
            })
            .collect();
        assert_eq!(samples, [1, 1, 0, 0, 1]);
        p.write(6, 0x3f).unwrap();
        assert_eq!(p.output(), 1);
        p.timer(false);
        assert_eq!(p.output(), 0);
    }

    // RM §22.1, PIOC §§3.6, 5.15–16. Receive through both bit transfer paths.
    #[test]
    fn codec_roundtrip() {
        for mode in [0, 64] {
            for bit in [0, 128] {
                let mut tx = Pioc::default();
                let mut rx = Pioc::default();
                tx.write(12, 128 | mode).unwrap();
                rx.write(12, mode).unwrap();
                for p in [&mut tx, &mut rx] {
                    p.write(8, 15 | bit).unwrap();
                }
                for i in 0..16 {
                    tx.codec(0);
                    rx.codec(tx.output());
                    assert_eq!(rx.read(12, 0).unwrap() & 16 != 0, i >= 12);
                }
                let mut ram = vec![0; 20480];
                ram[0x4002..0x4006].copy_from_slice(&[0x1d, 0, 0xeb, 0]);
                rx.step(&ram, 0).unwrap();
                rx.step(&ram, 0).unwrap();
                assert_eq!((rx.sfr[3] & 1, rx.sfr[31]), (bit >> 7, bit >> 4));
            }
        }
    }
}

#[cfg(test)]
mod contracts {
    use super::*;
    fn issue(p: &mut Pioc, op: u16, pins: u8) -> Result<(), String> {
        let mut ram = [0; 20480];
        let i = 0x4000 + 2 * p.pc.max(1) as usize;
        ram[i..i + 2].copy_from_slice(&op.to_le_bytes());
        p.step(&ram, pins)
    }

    // CHRISC8B §§2–3, PIOC §§3.1–3.3, 5.6. A taken transfer always flushes the pipeline.
    #[test]
    fn pages_and_cycles() {
        for (pc, op, target) in [
            (1, 0x6002, 2),
            (1, 0x7002, 2),
            (0x401, 0x3002, 0x402),
            (0x501, 0x8002, 0x502),
            (1, 0x1002, 2),
            (1, 0x18, 2),
            (1, 0x5020, 3),
        ] {
            let mut p = Pioc {
                pc,
                ..Default::default()
            };
            if op == 0x1002 {
                p.acc = 2;
            }
            issue(&mut p, op, 0).unwrap();
            assert_eq!((p.pc, p.stall), (target, true), "{op:x}");
            issue(&mut p, 4, 0).unwrap();
            assert_eq!((p.pc, p.stall), (target, false));
        }
    }

    // PIOC §§3.3, 5.5 and CHRISC8B §2. POPAS restores only A, C and Z.
    #[test]
    fn stack_status() {
        let mut p = Pioc::default();
        for i in 0..6 {
            p.acc = i;
            p.write(3, 5).unwrap();
            issue(&mut p, 0x20, 0).unwrap();
            assert_eq!(p.read(3, 0).unwrap(), 21);
        }
        assert!(issue(&mut p, 0x20, 0).is_err());
        p.write(3, 42).unwrap();
        for i in (0..6).rev() {
            issue(&mut p, 0x24, 0).unwrap();
            assert_eq!((p.acc, p.sfr[3]), (i, 47));
        }
        assert_eq!(p.read(3, 0).unwrap(), 47);
        assert!(issue(&mut p, 0x24, 0).is_err());
    }

    // PIOC §§3.5, 5.4, 5.8, 5.14–16.
    #[test]
    fn sampling_and_latches() {
        let mut p = Pioc::default();
        p.write(12, 32).unwrap();
        issue(&mut p, 0x1e, 1).unwrap();
        assert_eq!(p.sfr[3], 0);
        issue(&mut p, 0x1e, 0).unwrap();
        assert_eq!(p.sfr[3], 1);
        for op in [0x13, 0x12, 0x12] {
            issue(&mut p, op, 0).unwrap();
        }
        assert_eq!(p.pc, 5);
        issue(&mut p, 0x1008, 1).unwrap();
        assert_eq!(p.edges, 0);
        p.sfr[9] = 30;
        p.sfr[28] = 32;
        issue(&mut p, 0x201, 1).unwrap();
        assert_eq!((p.sfr[9], p.sfr[28]), (31, 0));
        p.sfr[28] = 32;
        issue(&mut p, 0x581e, 1).unwrap();
        assert_eq!(p.sfr[28], 0);
    }

    // PIOC §§4–5, 5.11–17. The hart writes after the eMCU on the same clock.
    #[test]
    fn host_view() {
        let mut f = Fabric::default();
        f.pioc.sfr[3] = 47;
        f.pioc.sfr[6] = 48;
        assert_eq!(f.pioc_access(0, 4, None).unwrap(), 0);
        assert_eq!(f.pioc_access(6, 1, None).unwrap(), 48);
        f.pioc.sfr[3] = 2;
        assert_eq!(f.pioc_access(6, 1, None).unwrap(), 16);
        f.pioc_access(8, 4, Some(0xff)).unwrap();
        f.pioc_access(12, 4, Some(0xe0)).unwrap();
        f.pioc.acc = 45;
        f.ram[0x4002..0x4004].copy_from_slice(&0x1020u16.to_le_bytes());
        f.pioc_event().unwrap();
        f.pioc_access(32, 1, Some(77)).unwrap();
        assert_eq!(f.pioc.data[0], 77);
        f.pioc_access(28, 1, Some(2)).unwrap();
        assert_eq!(
            (f.pioc.data[0], f.pioc.sfr[3], f.pioc.read(12, 0).unwrap()),
            (0, 2, 16)
        );
    }
    // PIOC §§3.5, 5.15–16. A change to TX_O0 queues the next bit.
    #[test]
    fn tail_and_double_buffer() {
        let mut p = Pioc::default();
        p.write(12, 128).unwrap();
        p.write(8, 15).unwrap();
        for i in 0..32 {
            p.codec(0);
            if i == 1 {
                p.write(8, 143).unwrap();
            }
            assert_eq!(p.output() == 1, if i < 16 { i < 4 } else { i < 28 });
            assert_eq!(p.tail(), i % 16 >= 12);
            assert_eq!(p.read(12, 0).unwrap() & 15, (i % 16) / 8);
        }
        p.write(8, 0).unwrap();
        assert!(p.tail());
        assert_eq!(p.codec_phase, 0);
    }

    // CHRISC8B §§2–3. Exercise both destinations with C and Z initially set.
    #[test]
    fn alu_flags_and_skips() {
        for (op, value, flags, skip) in [
            (2, 255, 1, false),
            (4, 0, 5, false),
            (5, 254, 1, false),
            (6, 0, 5, true),
            (7, 254, 5, false),
            (8, 255, 5, false),
            (9, 1, 1, false),
            (10, 255, 1, false),
            (11, 254, 1, false),
            (12, 0, 5, false),
            (13, 254, 0, false),
            (14, 255, 5, false),
            (15, 255, 5, false),
        ] {
            for dest in [0, 4096] {
                let mut p = Pioc {
                    acc: 1,
                    ..Default::default()
                };
                p.data[0] = 255;
                p.sfr[3] = 5;
                issue(&mut p, op << 8 | dest | 32, 0).unwrap();
                assert_eq!(
                    (p.acc, p.data[0]),
                    if dest == 0 { (value, 255) } else { (1, value) }
                );
                assert_eq!((p.sfr[3], p.stall), (flags, skip));
            }
        }
        for (op, value, flags) in [
            (0x2800, 0, 1),
            (0x2900, 0, 5),
            (0x2a80, 129, 1),
            (0x2b01, 0, 5),
            (0x2cff, 0, 5),
            (0x2d00, 255, 1),
            (0x2eff, 1, 5),
            (0x2f01, 1, 4),
        ] {
            let mut p = Pioc {
                acc: 1,
                ..Default::default()
            };
            p.sfr[3] = 1;
            issue(&mut p, op, 0).unwrap();
            assert_eq!((p.acc, p.sfr[3], p.stall), (value, flags, false));
        }
    }

    // PIOC §§3.2–5.4. The clock gate transfers ownership even during sleep.
    #[test]
    fn rom_and_reset() {
        let mut f = Fabric::default();
        f.access(SRAM + 0x4000, 2, Some(0xffff)).unwrap();
        f.pioc_access(28, 1, Some(1)).unwrap();
        assert!(f.access(SRAM + 0x4000, 2, None).is_err());
        assert!(f.quiet_access(SRAM + 0x4000, 2, Some(0)).is_none());
        for op in 12..=15 {
            let mut p = Pioc::default();
            issue(&mut p, op, 0).unwrap();
            assert!(p.sleeping);
        }
        f.pioc.sfr[3] = 47;
        f.pioc.sfr[4] = 45;
        f.reset().unwrap();
        assert_eq!((f.pioc.sfr[3], f.pioc.sfr[4]), (10, 45));
        assert_eq!(f.access(SRAM + 0x4000, 2, None).unwrap(), 0xffff);
    }
}

#[cfg(test)]
mod examples;
