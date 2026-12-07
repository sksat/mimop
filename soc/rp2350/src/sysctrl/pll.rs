//! RP2350 PLL registers, datasheet §8.9.
use super::xosc::XOSC_HZ;
use essiun_rp_common::write_kind::WriteKind;

pub const SYS_BASE: u32 = 0x4005_0000;
pub const USB_BASE: u32 = 0x4005_8000;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pll {
    cs: u32,
    pwr: u32,
    fbdiv: u32,
    prim: u32,
    inte: u32,
    intf: u32,
    intr: u32,
    lock_n: bool,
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
            lock_n: false,
        }
    }
}
impl Pll {
    pub fn locked(&self, stable: bool) -> bool {
        stable && self.pwr & 0x21 == 0 && self.cs & 0x3f != 0 && (16..=320).contains(&self.fbdiv)
    }
    pub fn output_hz(&self, stable: bool) -> Option<u64> {
        // CS.BYPASS (datasheet §8.6.4) routes FREF — the crystal oscillator's
        // XIN input (§8.6.1) — straight to FOUTPOSTDIV.
        if self.cs & (1 << 8) != 0 {
            return stable.then_some(XOSC_HZ);
        }
        if !self.locked(stable) || self.pwr & 8 != 0 {
            return None;
        }
        let p1 = (self.prim >> 16) & 7;
        let p2 = (self.prim >> 12) & 7;
        (p1 != 0 && p2 != 0)
            .then(|| XOSC_HZ * u64::from(self.fbdiv) / u64::from((self.cs & 63) * p1 * p2))
    }
    fn mark_unlocked(&mut self) {
        if !self.lock_n {
            self.lock_n = true;
            self.intr |= 1;
        }
    }
    pub fn read(&self, offset: u32, stable: bool) -> u32 {
        match offset {
            0 => {
                (self.cs & !(1 << 30))
                    | (u32::from(self.lock_n) << 30)
                    | (u32::from(self.locked(stable)) << 31)
            }
            4 => self.pwr,
            8 => self.fbdiv,
            12 => self.prim,
            16 => self.intr,
            20 => self.inte,
            24 => self.intf,
            28 => (self.intr | self.intf) & self.inte,
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind, stable: bool) {
        let was_locked = self.locked(stable);
        let (reg, mask) = match offset {
            0 => {
                w1c(&mut self.lock_n, value, 1 << 30, kind);
                (&mut self.cs, 0x13f)
            }
            4 => (&mut self.pwr, 0x2d),
            8 => (&mut self.fbdiv, 0xfff),
            12 => (&mut self.prim, 0x0007_7000),
            20 => (&mut self.inte, 1),
            24 => (&mut self.intf, 1),
            16 => {
                let mut sticky = self.intr & 1 != 0;
                w1c(&mut sticky, value, 1, kind);
                self.intr = u32::from(sticky);
                return;
            }
            _ => return,
        };
        *reg = kind.apply(*reg, value) & mask;
        if was_locked && !self.locked(stable) {
            self.mark_unlocked();
        }
    }
}

fn w1c(flag: &mut bool, value: u32, bit: u32, kind: WriteKind) {
    if value & bit == 0 {
        return;
    }
    *flag = if kind == WriteKind::Xor {
        !*flag
    } else {
        false
    };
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
        p.write(8, 125, WriteKind::Normal, true);
        p.write(4, 0, WriteKind::Normal, true);
        p.write(12, (5 << 16) | (2 << 12), WriteKind::Normal, true);
        assert_eq!(p.read(0, false) >> 31, 0);
        assert_eq!(p.read(0, true) >> 31, 1);
        assert_eq!(p.output_hz(true), Some(150_000_000));
        p.write(0, 1 << 31, WriteKind::Set, true);
        assert_eq!(p.read(0, true) >> 31, 1);
        p.write(4, 1, WriteKind::Set, true);
        assert_eq!(p.read(0, true) >> 31, 0);
    }

    #[test]
    fn bypass_passes_the_reference_and_lock_loss_is_sticky() {
        let mut p = Pll::default();
        p.write(8, 125, WriteKind::Normal, true);
        p.write(4, 0, WriteKind::Normal, true);
        p.write(12, (5 << 16) | (2 << 12), WriteKind::Normal, true);
        p.write(0, 1 << 8, WriteKind::Set, true);
        assert_eq!(p.output_hz(true), Some(XOSC_HZ));
        p.write(4, 1, WriteKind::Set, true);
        assert_ne!(p.read(0, true) & (1 << 30), 0);
        assert_eq!(p.read(16, true) & 1, 1);
        assert_eq!(p.output_hz(true), Some(XOSC_HZ));
        p.write(16, 1, WriteKind::Normal, true);
        assert_eq!(p.read(16, true) & 1, 0);
        p.write(0, 1 << 30, WriteKind::Normal, true);
        assert_eq!(p.read(0, true) & (1 << 30), 0);
    }

    #[test]
    fn reprogramming_out_of_range_latches_lock_loss() {
        let mut p = Pll::default();
        p.write(8, 125, WriteKind::Normal, true);
        p.write(4, 0, WriteKind::Normal, true);
        p.write(12, (5 << 16) | (2 << 12), WriteKind::Normal, true);
        assert_eq!(p.read(0, true) & (1 << 30), 0);
        p.write(8, 15, WriteKind::Normal, true);
        assert_ne!(p.read(0, true) & (1 << 30), 0);
        assert_eq!(p.read(16, true) & 1, 1);
    }

    #[test]
    fn ints_masks_forced_interrupts() {
        let mut p = Pll::default();
        p.write(24, 1, WriteKind::Normal, true);
        assert_eq!(p.read(28, true), 0);
        p.write(20, 1, WriteKind::Normal, true);
        assert_eq!(p.read(28, true), 1);
        p.write(20, 0, WriteKind::Normal, true);
        p.write(16, 1, WriteKind::Normal, true);
        assert_eq!(p.read(28, true), 0);
    }
}
