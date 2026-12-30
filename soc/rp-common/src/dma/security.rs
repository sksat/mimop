//! RP2350 §§10.7, 12.6.6. The DMA compares SP > SU > NSP > NSU.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Security {
    pub(super) channels: [u8; 16],
    irq: [u8; 4],
    pub(super) misc: u32,
    ctrl: u32,
    regions: [[u32; 2]; 8],
}
impl Default for Security {
    fn default() -> Self {
        Self {
            channels: [3; 16],
            irq: [3; 4],
            misc: 1023,
            ctrl: 0,
            regions: [[0; 2]; 8],
        }
    }
}

// RP2040 has no security registers to save.
#[derive(Clone, Debug, Default)]
pub(super) struct Protection<const N: usize>(pub Security);
impl<const N: usize> Serialize for Protection<N> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if N == 16 {
            self.0.serialize(s)
        } else {
            ().serialize(s)
        }
    }
}
impl<'de, const N: usize> Deserialize<'de> for Protection<N> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if N == 16 {
            Security::deserialize(d).map(Self)
        } else {
            <()>::deserialize(d)?;
            Ok(Self::default())
        }
    }
}

impl<const N: usize> DmaControllerN<N> {
    pub fn level(&self, ch: usize) -> u8 {
        self.protection.0.channels[ch] & 3
    }
    fn visible(&self, level: u8) -> u32 {
        if level == 3 {
            return 0xffff;
        }
        (0..16).fold(0, |m, i| m | ((self.level(i) <= level) as u32) << i)
    }
    pub(super) fn refresh_security(&mut self) {
        if N == 16 {
            self.irq_visible = self.protection.0.irq.map(|level| self.visible(level));
            self.refresh_irq_cache();
            for i in 0..N {
                self.classify(i);
            }
        }
    }
    pub(super) fn protected(&self, i: usize) -> bool {
        let s = &self.protection.0;
        self.level(i) != 3 || s.ctrl & 6 != 0 || s.regions.iter().any(|r| r[1] & 1 != 0)
    }
    pub fn mpu_allows(&self, ch: usize, addr: u32) -> bool {
        let s = &self.protection.0;
        if self.level(ch) == 3 {
            return true;
        }
        let required = s
            .regions
            .iter()
            .find(|[bar, lar]| lar & 1 != 0 && addr >= *bar && addr <= (*lar | 31))
            .map_or(s.ctrl, |r| r[1]);
        u32::from(self.level(ch)) >= ((required >> 1) & 3)
    }
    fn security_reg(&mut self, off: u32) -> Option<(&mut u32, u32)> {
        let s = &mut self.protection.0;
        Some(match off {
            0x4d0 => (&mut s.misc, 1023),
            0x500 => (&mut s.ctrl, 14),
            0x504..=0x540 => {
                let i = ((off - 0x504) / 4) as usize;
                (
                    &mut s.regions[i / 2][i % 2],
                    if i % 2 == 0 { !31 } else { !24 },
                )
            }
            _ => return None,
        })
    }
    pub(super) fn read_security(&self, off: u32) -> u32 {
        let s = &self.protection.0;
        match off {
            0x480..=0x4bc => s.channels[((off - 0x480) / 4) as usize].into(),
            0x4c0..=0x4cc => s.irq[((off - 0x4c0) / 4) as usize].into(),
            0x4d0 => s.misc,
            0x500 => s.ctrl,
            0x504..=0x540 => {
                let i = ((off - 0x504) / 4) as usize;
                s.regions[i / 2][i % 2]
            }
            _ => 0,
        }
    }
    pub(super) fn write_security(&mut self, off: u32, v: u32, k: WriteKind) {
        let data = k.apply(self.read_security(off), v);
        let s = &mut self.protection.0;
        match off {
            0x480..=0x4bc => {
                let c = &mut s.channels[((off - 0x480) / 4) as usize];
                if *c & 4 == 0 {
                    *c = data as u8 & 7;
                }
            }
            0x4c0..=0x4cc => s.irq[((off - 0x4c0) / 4) as usize] = data as u8 & 3,
            _ => {
                if let Some((r, m)) = self.security_reg(off) {
                    *r = data & m;
                }
            }
        }
        self.refresh_security();
    }
    #[inline]
    pub fn register_allowed(&self, off: u32, level: u8, write: bool) -> bool {
        if level == 3 {
            return true;
        }
        let s = &self.protection.0;
        match off {
            0..=0x3ff => level >= self.level((off / 64) as usize),
            0x800..=0xbff => level >= self.level(((off - 0x800) / 64) as usize),
            0x404..=0x43c if off & 15 != 0 => level >= s.irq[((off - 0x400) / 16) as usize],
            0x440..=0x44c => u32::from(level) >= (s.misc >> ((off - 0x440) / 2 + 2) & 3),
            0x454 | 0x458 => u32::from(level) >= s.misc & 3,
            0x480..=0x4d0 => !write || level & 1 != 0,
            0x500..=0x540 => level & 1 != 0,
            _ => true,
        }
    }
    pub fn register_read(&self, off: u32, level: u8) -> u32 {
        let v = self.read_reg(off);
        match off {
            0x400 | 0x464 => v & self.visible(level),
            0x504..=0x540 if level == 1 => {
                let s = &self.protection.0;
                if s.ctrl & 8 != 0 || s.regions[((off - 0x504) / 8) as usize][1] & 4 != 0 {
                    v & 31
                } else {
                    v
                }
            }
            _ => v,
        }
    }
    pub fn register_write(
        &mut self,
        off: u32,
        level: u8,
        mut value: u32,
        mut kind: WriteKind,
        tick: Tick,
    ) {
        if level != 3 {
            match off {
                0x400 | 0x450 | 0x464 => value &= self.visible(level),
                0x480..=0x540 => {
                    let old = self.read_reg(off);
                    let p = match off {
                        0x480..=0x4cc => 1,
                        0x508..=0x540 if off & 7 == 0 => 2,
                        _ => return,
                    };
                    if old & (p << 1) != 0 {
                        return;
                    }
                    value = (old & !p) | (kind.apply(old, value) & p);
                    kind = WriteKind::Normal;
                }
                _ => {}
            }
        }
        self.write_reg_at(off, value, kind, tick);
    }
}
