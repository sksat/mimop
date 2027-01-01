//! RP2040 VREG_AND_CHIP_RESET (datasheet §§2.10.6, 2.11).

use crate::bus::WriteKind;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Vreg {
    vreg: u32,
    bod: u32,
    chip_reset: u32,
}

impl Default for Vreg {
    fn default() -> Self {
        Self {
            // Register reset value 0xb1 (EN=1, HIZ=0) plus ROK: the regulator
            // is in regulation long before firmware can read it.
            vreg: 0xb1 | (1 << 12),
            bod: 0x91,
            chip_reset: 1 << 8,
        }
    }
}

impl Vreg {
    /// rst_n_run records that the RUN pin caused the last chip reset.
    pub fn reset_run(&mut self) {
        *self = Self::new();
        self.chip_reset = 1 << 16;
    }

    pub(crate) fn reset_rescue(&mut self) {
        *self = Self::new();
        self.chip_reset = (1 << 20) | (1 << 24);
    }

    /// The chip-level reset latch survives PSM watchdog resets.
    pub fn reset_psm_domain(&mut self) {
        let chip_reset = self.chip_reset;
        *self = Self::new();
        self.chip_reset = chip_reset;
    }
    pub fn new() -> Self {
        Self::default()
    }
    pub fn contains(address: u32) -> bool {
        (0x4006_4000..0x4006_5000).contains(&address)
    }
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0 => self.vreg,
            4 => self.bod,
            8 => self.chip_reset,
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        match offset {
            0 => {
                let next = kind.apply(self.vreg, value);
                // ROK is read-only; it follows EN and HIZ without regulator delay.
                self.vreg = (next & 0xf3) | if next & 3 == 1 { 1 << 12 } else { 0 };
            }
            4 => self.bod = kind.apply(self.bod, value) & 0xf1,
            8 => {
                // PSM_RESTART_FLAG is write-one-to-clear; other bits are read-only.
                if kind.apply(0, value) & (1 << 24) != 0 {
                    self.chip_reset &= !(1 << 24);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_and_read_only_status() {
        let mut v = Vreg::new();
        assert_eq!((v.read(0), v.read(4), v.read(8)), (0x10b1, 0x91, 1 << 8));
        v.write(0, 0x1fff, WriteKind::Normal);
        assert_eq!(v.read(0), 0xf3);
        v.write(0, 2, WriteKind::Normal);
        assert_eq!(v.read(0), 2);
        v.write(8, u32::MAX, WriteKind::Normal);
        assert_eq!(v.read(8), 1 << 8);
    }

    #[test]
    fn aliases_preserve_register_masks() {
        let mut v = Vreg::new();
        v.write(4, 0x20, WriteKind::Set);
        assert_eq!(v.read(4), 0xb1);
        v.write(4, 1, WriteKind::Clr);
        assert_eq!(v.read(4), 0xb0);
    }
}
