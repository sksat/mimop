//! RP2040 system and USB PLLs (§2.18 PLL).

use crate::bus::WriteKind;
use crate::xosc::XOSC_HZ;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Pll {
    base: u32,
    cs: u32,
    pwr: u32,
    fbdiv: u32,
    prim: u32,
}

impl Pll {
    pub fn new(base: u32) -> Self {
        Self {
            base,
            cs: 1,
            pwr: 0x2d,
            fbdiv: 0,
            prim: 0x0007_7000,
        }
    }
    pub fn contains(&self, addr: u32) -> bool {
        (self.base..self.base + 0x1000).contains(&addr)
    }
    pub fn locked(&self, xosc_stable: bool) -> bool {
        // §2.18: lock acquisition delay is omitted once power and dividers are valid.
        xosc_stable
            && self.pwr & ((1 << 0) | (1 << 5)) == 0
            && self.cs & 0x3f != 0
            && (16..=320).contains(&self.fbdiv)
    }
    pub fn output_hz(&self, xosc_stable: bool) -> Option<u64> {
        // CS.BYPASS passes the reference clock to the output.
        if self.cs & (1 << 8) != 0 {
            return xosc_stable.then_some(XOSC_HZ);
        }
        if !self.locked(xosc_stable) || self.pwr & (1 << 3) != 0 {
            return None;
        }
        let post1 = (self.prim >> 16) & 7;
        let post2 = (self.prim >> 12) & 7;
        if post1 == 0 || post2 == 0 {
            return None;
        }
        Some(
            ((u128::from(XOSC_HZ) * u128::from(self.fbdiv))
                / u128::from((self.cs & 0x3f) * post1 * post2)) as u64,
        )
    }
    pub fn read(&self, offset: u32, xosc_stable: bool) -> u32 {
        match offset {
            0 => self.cs | (u32::from(self.locked(xosc_stable)) << 31),
            4 => self.pwr,
            8 => self.fbdiv,
            12 => self.prim,
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        match offset {
            0 => self.cs = kind.apply(self.cs, value) & 0x13f,
            4 => self.pwr = kind.apply(self.pwr, value) & 0x2d,
            8 => self.fbdiv = kind.apply(self.fbdiv, value) & 0xfff,
            12 => self.prim = kind.apply(self.prim, value) & 0x0007_7000,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_requires_power_reference_and_valid_dividers() {
        let mut p = Pll::new(0x4002_8000);
        assert_eq!(p.read(0, true) >> 31, 0);
        p.write(8, 125, WriteKind::Normal);
        p.write(12, (3 << 16) | (4 << 12), WriteKind::Normal);
        p.write(4, 0, WriteKind::Normal);
        assert_eq!(p.read(0, false) >> 31, 0);
        assert_eq!(p.read(0, true) >> 31, 1);
        assert_eq!(p.output_hz(true), Some(125_000_000));
        p.write(0, 1, WriteKind::Clr);
        assert!(!p.locked(true));
    }
}
