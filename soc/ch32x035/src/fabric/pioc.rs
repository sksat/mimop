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
}
impl Pioc {
    pub(super) fn running(&self) -> bool {
        self.sfr[28] & 3 == 1 && !self.reset
    }
    pub(super) fn irq(&self) -> bool {
        self.sfr[28] & 128 != 0
    }
    fn read(&self, reg: u8, input: u8) -> Result<u8, String> {
        Ok(match reg {
            2 => self.pc as u8,
            3 => self.sfr[3] | (u8::from(!self.stack.is_empty()) << 5),
            10 | 28..=31 => self.sfr[reg as usize],
            11 => {
                let out = self.sfr[11];
                out | ((input ^ out) << 2) | (input << 4) | (((input ^ (input >> 1)) & 1) << 7)
            }
            32..=63 => self.data[usize::from(reg - 32)],
            _ => return Err(format!("unsupported PIOC read {reg:#x}")),
        })
    }
    fn write(&mut self, reg: u8, v: u8) -> Result<(), String> {
        match reg {
            3 if v & !15 == 0 => self.sfr[3] = v,
            10 | 11 if v & !3 == 0 => self.sfr[reg as usize] = v,
            29 => {
                self.sfr[29] = v;
                self.sfr[28] |= 0xc0;
            }
            31 => self.sfr[31] = v,
            32..=63 => self.data[usize::from(reg - 32)] = v,
            _ => return Err(format!("unsupported PIOC write {reg:#x}={v:#x}")),
        }
        Ok(())
    }
    fn step(&mut self, ram: &[u8], input: u8) -> Result<(), String> {
        let i = 0x4000 + 2 * usize::from(self.pc);
        let bytes = ram.get(i..i + 2).ok_or("PIOC PC outside 2K words")?;
        let op = u16::from_le_bytes([bytes[0], bytes[1]]);
        let r = op as u8;
        let bit = 1u8 << ((op >> 8) & 7);
        let mut next = self.pc + 1;
        let prev = std::mem::replace(&mut self.previous, input);
        match op {
            0 => {}
            4 => self.acc = 0,
            0x10 | 0x12..=0x17 => {
                let ready = match op {
                    0x10 => self.sfr[28] & 64 == 0,
                    0x12 => prev & !input & 1 != 0,
                    0x13 => input & !prev & 1 != 0,
                    0x14 => self.sfr[28] & 32 != 0,
                    0x15 => (prev ^ input) & 2 != 0,
                    0x16 => (prev ^ input) & 1 == 0,
                    _ => (prev ^ input) & 1 != 0,
                };
                if !ready {
                    next = self.pc;
                }
            }
            0x30 => next = self.stack.pop().ok_or("PIOC return stack empty")?,
            0x100..=0x1ff => self.write(r, 0)?,
            0x200..=0x2ff => {
                self.acc = self.read(r, input)?;
                if r == 30 {
                    self.sfr[28] &= !32;
                }
            }
            0x1000..=0x10ff => self.write(r, self.acc)?,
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
            0x7000..=0x77ff => {
                if self.stack.len() >= 6 {
                    return Err("PIOC six-level stack full".into());
                }
                self.stack.push(next);
                next = op & 0x7ff;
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
