//! RP2350 RESETS, datasheet §7.5.3.
use essiun_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4002_0000;
pub const MASK: u32 = 0x1fff_ffff;
const BOOT_RELEASED: u32 = (1 << 7) | (1 << 10) | (1 << 28);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Resets {
    pub reset: u32,
    wdsel: u32,
}
impl Default for Resets {
    fn default() -> Self {
        // Datasheet §5.2.2 Prepare for Image Boot releases USB and QSPI pads/IO
        // before transferring to an IMAGE_DEF target.
        Self {
            reset: MASK & !BOOT_RELEASED,
            wdsel: 0,
        }
    }
}
impl Resets {
    pub fn assert_watchdog_selected(&mut self) {
        self.reset |= self.wdsel;
    }
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0 => self.reset,
            4 => self.wdsel,
            8 => !self.reset & MASK,
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        match offset {
            0 => self.reset = kind.apply(self.reset, value) & MASK,
            4 => self.wdsel = kind.apply(self.wdsel, value) & MASK,
            _ => {}
        }
    }
}
#[cfg(test)]
mod watchdog_tests {
    use super::*;

    #[test]
    fn watchdog_selection_is_held_in_reset_until_software_releases_it() {
        let mut resets = Resets::default();
        resets.write(0, 0, WriteKind::Normal);
        resets.write(4, 1 << 26, WriteKind::Normal);
        resets.assert_watchdog_selected();
        assert_eq!(resets.read(0) & (1 << 26), 1 << 26);
        assert_eq!(resets.read(8) & (1 << 26), 0);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boot_state_done_and_rw_mask() {
        let mut r = Resets::default();
        assert_eq!(r.read(0), MASK & !BOOT_RELEASED);
        assert_eq!(r.read(4), 0);
        assert_eq!(r.read(8), BOOT_RELEASED);
        r.write(0, u32::MAX, WriteKind::Normal);
        assert_eq!(r.read(0), MASK);
        r.write(0, 1 << 14, WriteKind::Clr);
        assert_eq!(r.read(8), 1 << 14);
        r.write(8, u32::MAX, WriteKind::Normal);
        assert_eq!(r.read(8), 1 << 14);
    }
}
