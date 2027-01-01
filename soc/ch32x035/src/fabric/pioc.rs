//! Shared SRAM and host handshake follow ch32-hal's pioc driver.
//! Instruction fields follow pioc-core 0.1.1. RM §22 supplies the clock and stack depth.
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
    codec_one: bool,
}
impl Pioc {
    pub(super) fn running(&self) -> bool {
        self.sfr[28] & 3 == 1 && !self.reset
    }
    pub(super) fn irq(&self) -> bool {
        self.sfr[28] & 128 != 0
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
            3 => self.sfr[3] | (u8::from(!self.stack.is_empty()) << 5),
            12 => {
                self.sfr[12]
                    | self.codec_phase >> 3
                    | (u8::from(self.codec_phase != 0 && self.codec_phase == self.sfr[8] & 127)
                        << 4)
            }
            4..=10 | 28..=31 => self.sfr[reg as usize],
            11 => {
                let out = self.sfr[11];
                out | ((input ^ out) << 2) | (input << 4) | (((input ^ (input >> 1)) & 1) << 7)
            }
            r @ 32..=63 => self.data[usize::from(r - 32)],
            _ => return Err(format!("unsupported PIOC read {reg:#x}")),
        })
    }
    fn write(&mut self, reg: u8, v: u8) -> Result<(), String> {
        let reg = self.address(reg)?;
        match reg {
            3 if v & !63 == 0 => self.sfr[3] = v & 31,
            4 | 5 | 7 | 8 | 9 => self.sfr[reg as usize] = v,
            6 if v & !47 == 0 => {
                self.sfr[6] = v;
                self.prescaler = 0;
            }
            12 if v & 0x60 == 0 => self.sfr[12] = v & 128,
            10 | 11 if v & !3 == 0 => self.sfr[reg as usize] = v,
            28 if (v ^ self.sfr[28]) & 127 == 0 => self.sfr[28] = v,
            29 => {
                self.sfr[29] = v;
                self.sfr[28] |= 0xc0;
            }
            31 => self.sfr[31] = v,
            r @ 32..=63 => self.data[usize::from(r - 32)] = v,
            _ => return Err(format!("unsupported PIOC write {reg:#x}={v:#x}")),
        }
        Ok(())
    }
    fn timer(&mut self) -> bool {
        let control = self.sfr[6];
        if control & 32 == 0 {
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
        overflow
    }
    fn codec(&mut self) -> bool {
        let period = u16::from(self.sfr[8] & 127) + 1;
        if self.sfr[12] & 128 == 0 || period == 1 {
            self.codec_phase = 0;
            return false;
        }
        if u16::from(self.codec_phase) >= period {
            self.codec_phase = 0;
        }
        if self.codec_phase == 0 {
            self.codec_one = self.sfr[8] & 128 != 0;
        }
        let high = u16::from(self.codec_phase) * 4 < period * if self.codec_one { 3 } else { 1 };
        self.sfr[11] = self.sfr[11] & !1 | u8::from(high);
        self.codec_phase += 1;
        if u16::from(self.codec_phase) == period {
            self.codec_phase = 0;
            return true;
        }
        false
    }
    fn flags(&mut self, value: u8, carry: Option<bool>) {
        self.sfr[3] = (self.sfr[3] & !4) | (u8::from(value == 0) << 2);
        if let Some(c) = carry {
            self.sfr[3] = (self.sfr[3] & !1) | u8::from(c);
        }
    }
    fn step(&mut self, ram: &[u8], input: u8) -> Result<(), String> {
        let i = 0x4000 + 2 * usize::from(self.pc);
        let bytes = ram.get(i..i + 2).ok_or("PIOC PC outside 2K words")?;
        let op = u16::from_le_bytes([bytes[0], bytes[1]]);
        let r = op as u8;
        let bit = 1u8 << ((op >> 8) & 7);
        let mut next = self.pc + 1;
        let prev = std::mem::replace(&mut self.previous, input);
        let timeout = self.timer();
        let done = self.codec();
        match op {
            0..=3 => {}
            4..=7 => {
                self.acc = 0;
                self.flags(0, None);
            }
            0x18 => {
                let addr = usize::from(u16::from_le_bytes([self.sfr[4], self.acc]));
                let i = 0x4000 + 2 * addr;
                let word = ram.get(i..i + 2).ok_or("PIOC code read outside 2K words")?;
                self.acc = word[0];
                self.sfr[4] = word[1];
            }
            0x1c | 0x1e | 0x1f => {
                let b = match op {
                    0x1c => self.sfr[3] ^ input,
                    0x1e => input,
                    _ => input >> 1,
                };
                self.sfr[3] = self.sfr[3] & !1 | b & 1;
            }
            0x10..=0x17 => {
                let ready = match op {
                    0x10 => self.sfr[28] & 64 == 0,
                    0x11 => done,
                    0x12 => prev & !input & 1 != 0,
                    0x13 => input & !prev & 1 != 0,
                    0x14 => self.sfr[28] & 32 != 0,
                    0x15 => (prev ^ input) & 2 != 0,
                    0x16 => (prev ^ input) & 1 == 0,
                    _ => (prev ^ input) & 1 != 0,
                };
                if !ready {
                    next = if timeout && self.sfr[3] & 16 != 0 {
                        0
                    } else {
                        self.pc
                    };
                }
            }
            0x20..=0x23 | 0x28..=0x2b | 0x7000..=0x77ff => {
                if self.stack.len() >= 6 {
                    return Err("PIOC six-level stack full".into());
                }
                let value = match op {
                    0x20..=0x23 => u16::from_le_bytes([self.acc, self.sfr[3]]),
                    0x28..=0x2b => u16::from(self.sfr[9]),
                    _ => {
                        let ret = next;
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
                        self.sfr[3] = (value >> 8) as u8 & 31;
                    }
                    0x2c..=0x2f => self.sfr[9] = value as u8,
                    _ => {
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
                let addr = if r & 32 == 0 { self.address(0)? } else { 31 };
                let mask = 1 << (r & 7);
                let value = self.read(addr, input)?;
                if port == 1 && r & 64 != 0 {
                    return Err("unsupported PIOC codec bit transfer".into());
                }
                if r & 64 == 0 {
                    let (dest, b) = match port {
                        0 => (3, 1),
                        1 => (8, 128),
                        _ => (11, port - 1),
                    };
                    self.sfr[dest] = (self.sfr[dest] & !b) | if value & mask != 0 { b } else { 0 };
                    if addr == 30 {
                        self.sfr[28] &= !32;
                    }
                } else {
                    let high = if port == 0 {
                        self.sfr[3] & 1 != 0
                    } else {
                        input & (port - 1) != 0
                    };
                    let old = if addr == 11 { value & 3 } else { value };
                    self.write(addr, (old & !mask) | if high { mask } else { 0 })?;
                }
            }
            0x100..=0x1ff => self.write(r, 0)?,
            0x200..=0x2ff => {
                self.acc = self.read(r, input)?;
                if self.address(r)? == 30 {
                    self.sfr[28] &= !32;
                }
            }
            0x1000..=0x10ff => self.write(r, self.acc)?,
            0x0400..=0x0fff | 0x1400..=0x1fff => {
                let x = self.read(r, input)?;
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
                if matches!(f, 6 | 7) {
                    next += u16::from(value == 0);
                } else if f != 8 {
                    self.flags(value, c);
                }
                if op & 4096 != 0 {
                    self.write(r, value)?;
                } else {
                    self.acc = value;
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
                    next = op & 1023;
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
                let value = self.read(r, input)?;
                match op >> 11 {
                    8 => self.write(r, (value & if r == 11 { 3 } else { 255 }) & !bit)?,
                    9 => self.write(r, (value & if r == 11 { 3 } else { 255 }) | bit)?,
                    10 => next += u16::from(value & bit == 0),
                    _ => next += u16::from(value & bit != 0),
                }
            }
            0x6000..=0x67ff => next = op & 0x7ff,
            0x8000..=0xffff => {
                if self.acc == ((op >> 8) as u8 & 127) {
                    next = u16::from(r);
                }
            }
            _ => {
                return Err(format!(
                    "unsupported PIOC RISC8B {op:#06x} at {:#x}",
                    self.pc
                ));
            }
        }
        self.pc = next;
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
    pub(super) fn pioc_drives(&self, af: &mut [Option<bool>; 24]) -> Result<(), String> {
        let p = &self.pioc;
        let enabled = p.sfr[28] >> 2 & p.sfr[10];
        if enabled == 0 {
            return Ok(());
        }
        for (i, pin) in self.pioc_pins().into_iter().enumerate() {
            if enabled & 1 << i != 0 && af[pin].replace(p.sfr[11] & 1 << i != 0).is_some() {
                return Err("PIOC output conflict".into());
            }
        }
        Ok(())
    }
    pub(super) fn pioc_event(&mut self) -> Result<(), String> {
        let prev = [self.pioc.sfr[10], self.pioc.sfr[11]];
        self.pioc.step(&self.ram, self.pioc_input())?;
        if self.pioc.sfr[10..12] != prev {
            self.resolve()?;
        }
        Ok(())
    }
    pub(super) fn pioc_access(&mut self, r: u8, w: Option<u32>) -> Result<u32, String> {
        if self.pioc.reset {
            return Err("PIOC held in reset".into());
        }
        if let Some(v) = w {
            let v = v as u8;
            let p = &mut self.pioc;
            match r {
                28 => {
                    if v & 2 != 0 {
                        *p = Pioc::default();
                    }
                    p.sfr[28] = (p.sfr[28] & 0xe0) | (v & 31);
                    self.resolve()?;
                }
                29 => p.sfr[28] &= !0xc0,
                30 => {
                    p.sfr[30] = v;
                    p.sfr[28] |= 32;
                }
                31..=63 => p.write(r, v)?,
                _ => return Err(format!("unsupported PIOC host write {r:#x}")),
            }
        }
        Ok(self.pioc.read(r, self.pioc_input())?.into())
    }
}
