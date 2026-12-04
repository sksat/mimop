//! RP2350 PLL registers, datasheet §8.9.
use super::xosc::XOSC_HZ;
use essiun_rp_common::write_kind::WriteKind;

pub const SYS_BASE: u32 = 0x4005_0000;
pub const USB_BASE: u32 = 0x4005_8000;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pll {
    cs: u32,
    pwr: u32,
    fbdiv: u32,
    prim: u32,
    inte: u32,
    intf: u32,
    intr: u32,
}
impl Default for Pll {
    fn default() -> Self {
        Self {
            cs: 1,
            pwr: 0x2d,
            fbdiv: 0,
            prim: 0x0007_7000,
            inte: 0,
            intf: 0,
            intr: 0,
        }
    }
}
impl Pll {
    pub fn locked(&self, stable: bool) -> bool {
        stable && self.pwr & 0x21 == 0 && self.cs & 0x3f != 0 && (16..=320).contains(&self.fbdiv)
    }
    pub fn output_hz(&self, stable: bool) -> Option<u64> {
        if !self.locked(stable) || self.pwr & 8 != 0 {
            return None;
        }
        let p1 = (self.prim >> 16) & 7;
        let p2 = (self.prim >> 12) & 7;
        (p1 != 0 && p2 != 0)
            .then(|| XOSC_HZ * u64::from(self.fbdiv) / u64::from((self.cs & 63) * p1 * p2))
    }
    pub fn read(&self, offset: u32, stable: bool) -> u32 {
        match offset {
            0 => self.cs | (u32::from(self.locked(stable)) << 31),
            4 => self.pwr,
            8 => self.fbdiv,
            12 => self.prim,
            16 => self.intr,
            20 => self.inte,
            24 => self.intf,
            28 => (self.intr & self.inte) | self.intf,
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        let (reg, mask) = match offset {
            0 => (&mut self.cs, 0x13f),
            4 => (&mut self.pwr, 0x2d),
            8 => (&mut self.fbdiv, 0xfff),
            12 => (&mut self.prim, 0x0007_7000),
            20 => (&mut self.inte, 1),
            24 => (&mut self.intf, 1),
            16 => {
                if kind == WriteKind::Normal {
                    self.intr &= !value & 1;
                }
                return;
            }
            _ => return,
        };
        *reg = kind.apply(*reg, value) & mask;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_lock_ro_and_output() {
        let mut p = Pll::default();
        assert_eq!(
            (p.read(0, true), p.read(4, true), p.read(12, true)),
            (1, 0x2d, 0x77000)
        );
        p.write(8, 125, WriteKind::Normal);
        p.write(4, 0, WriteKind::Normal);
        p.write(12, (5 << 16) | (2 << 12), WriteKind::Normal);
        assert_eq!(p.read(0, false) >> 31, 0);
        assert_eq!(p.read(0, true) >> 31, 1);
        assert_eq!(p.output_hz(true), Some(150_000_000));
        p.write(0, 1 << 31, WriteKind::Set);
        assert_eq!(p.read(0, true) >> 31, 1);
        p.write(4, 1, WriteKind::Set);
        assert_eq!(p.read(0, true) >> 31, 0);
    }
}
