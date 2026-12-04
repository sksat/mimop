//! RP2350 CLOCKS, datasheet §8.3 register list and per-slice fields.
use super::{
    pll::Pll,
    xosc::{XOSC_HZ, Xosc},
};
use crate::timer::SYS_CLK_HZ;
use essiun_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4001_0000;
// Ordered by register offset / 4 through INTS (0xd0). RO fields are absent
// from write masks, including SELECTED, ENABLED and status bits.
const MASKS: [u32; 53] = [
    0x0013_1de0,
    0xffff_ffff,
    0,
    0x0013_1de0,
    0xffff_ffff,
    0,
    0x0013_1de0,
    0xffff_ffff,
    0,
    0x0013_1de0,
    0xffff_ffff,
    0,
    0x63,
    0x00ff_0000,
    0,
    0xe1,
    0xffff_ffff,
    0,
    0x0000_0ce0,
    0x0003_0000,
    0,
    0x0013_0ce0,
    0x0003_0000,
    0,
    0x0013_0ce0,
    0x000f_0000,
    0,
    0x0013_0ce0,
    0x000f_0000,
    0,
    3,
    3,
    3,
    0x0001_11ff,
    0,
    0x000f_ffff,
    0x01ff_ffff,
    0x01ff_ffff,
    7,
    15,
    0xff,
    0,
    0,
    0xffff_ffff,
    0x7fff_ffff,
    0xffff_ffff,
    0x7fff_ffff,
    0,
    0,
    0,
    1,
    1,
    0,
];
const RESET: [u32; 53] = [
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0x41,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0,
    0,
    0xff,
    0,
    0,
    0,
    0x01ff_ffff,
    1,
    8,
    0,
    0,
    0,
    0xffff_ffff,
    0x7fff_ffff,
    0xffff_ffff,
    0x7fff_ffff,
    0,
    0,
    0,
    0,
    0,
    0,
];
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clocks {
    regs: [u32; 53],
}
impl Default for Clocks {
    fn default() -> Self {
        Self { regs: RESET }
    }
}
impl Clocks {
    pub fn read(&self, offset: u32) -> u32 {
        if offset > 0xd0 || offset & 3 != 0 {
            return 0;
        }
        match offset {
            0x38 => 1 << (self.regs[12] & 3),
            0x44 => 1 << (self.regs[15] & 1),
            0x08 | 0x14 | 0x20 | 0x2c | 0x50 | 0x5c | 0x68 | 0x74 => 1,
            0xbc | 0xc0 => 0, // ENABLED fanout is not modelled.
            0xd0 => (self.regs[49] & self.regs[50]) | self.regs[51],
            o if o <= 0x74 && o % 12 == 0 && o != 0x30 && o != 0x3c => {
                let v = self.regs[(o / 4) as usize];
                v | (u32::from(v & (1 << 11) != 0 && v & (1 << 10) == 0) << 28)
            }
            _ => self.regs[(offset / 4) as usize],
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        if offset > 0xd0 || offset & 3 != 0 {
            return;
        }
        let i = (offset / 4) as usize;
        self.regs[i] = (self.regs[i] & !MASKS[i]) | (kind.apply(self.regs[i], value) & MASKS[i]);
    }
    /// CPU/timers stay at the emulator's fixed 150 MHz; PL011 follows clk_peri.
    pub fn clk_peri_hz(&self, sys: &Pll, usb: &Pll, xosc: &Xosc, now: u64) -> Option<u64> {
        let ctrl = self.read(0x48);
        if ctrl & (1 << 11) == 0 || ctrl & (1 << 10) != 0 {
            return None;
        }
        let stable = xosc.stable(now);
        let source = match (ctrl >> 5) & 7 {
            0 => Some(SYS_CLK_HZ),
            1 => sys.output_hz(stable),
            2 => usb.output_hz(stable),
            4 if stable => Some(XOSC_HZ),
            _ => None,
        }?;
        let div = (self.read(0x4c) >> 16) & 3;
        Some(source / u64::from(if div == 0 { 4 } else { div }))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resets_masks_selected_and_divider() {
        let mut c = Clocks::default();
        assert_eq!(c.read(0x3c), 0x41);
        assert_eq!(c.read(0x84), 0xff);
        assert_eq!(c.read(0xac), u32::MAX);
        assert_eq!(c.read(0xb0), 0x7fff_ffff);
        c.write(0x3c, u32::MAX, WriteKind::Normal);
        assert_eq!(c.read(0x3c), 0xe1);
        assert_eq!(c.read(0x44), 2);
        c.write(0x44, 0, WriteKind::Normal);
        assert_eq!(c.read(0x44), 2);
        c.write(0x3c, 1, WriteKind::Clr);
        assert_eq!(c.read(0x44), 1);
        c.write(0x30, 2, WriteKind::Normal);
        assert_eq!(c.read(0x38), 4);
        c.write(0x48, 1 << 11, WriteKind::Normal);
        assert_eq!(
            c.clk_peri_hz(&Pll::default(), &Pll::default(), &Xosc::default(), 0),
            Some(SYS_CLK_HZ)
        );
        c.write(0x4c, 2 << 16, WriteKind::Normal);
        assert_eq!(
            c.clk_peri_hz(&Pll::default(), &Pll::default(), &Xosc::default(), 0),
            Some(SYS_CLK_HZ / 2)
        );
    }
    #[test]
    fn every_register_reset_and_writable_mask() {
        let mut c = Clocks::default();
        for (i, &expected) in RESET.iter().enumerate() {
            // SELECTED is a live one-hot view of SRC; the header's reset
            // literal describes an earlier mux state than CTRL's reset SRC.
            let expected = if i * 4 == 0x44 { 2 } else { expected };
            assert_eq!(
                c.read((i * 4) as u32),
                expected,
                "reset offset {:#x}",
                i * 4
            );
        }
        for (i, &mask) in MASKS.iter().enumerate() {
            c.write((i * 4) as u32, u32::MAX, WriteKind::Normal);
            assert_eq!(
                c.regs[i],
                (RESET[i] & !mask) | mask,
                "RW mask offset {:#x}",
                i * 4
            );
        }
    }
}
