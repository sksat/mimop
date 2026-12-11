//! RP2350 PSM register block.

use essiun_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4001_8000;

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Psm {
    regs: [u32; 3],
    pub forced_off: bool,
    #[serde(skip)]
    proc1_held: bool,
}

impl Psm {
    pub fn proc1_transition(&mut self) -> Option<bool> {
        let held = self.regs[1] & (1 << 24) != 0;
        if held == self.proc1_held {
            return None;
        }
        self.proc1_held = held;
        Some(held)
    }
    /// The first selected stage restarts the remainder of the PSM sequence.
    pub fn watchdog_reset_domains(&self) -> u32 {
        let selected = self.regs[2];
        if selected == 0 {
            0
        } else {
            0x01ff_ffff & !((selected & selected.wrapping_neg()) - 1)
        }
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0..=8 => self.regs[(off / 4) as usize],
            0xc => 0x01ff_ffff,
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind) {
        if off <= 8 {
            let r = &mut self.regs[(off / 4) as usize];
            *r = kind.apply(*r, val) & 0x01ff_ffff;
            if off == 4 && *r != 0 {
                self.forced_off = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_selection_restarts_every_later_stage() {
        let mut psm = Psm::default();
        assert_eq!(psm.watchdog_reset_domains(), 0);
        psm.write(8, 1 << 5, WriteKind::Normal);
        assert_eq!(psm.watchdog_reset_domains(), 0x01ff_ffe0);
        psm.write(8, 1 << 24, WriteKind::Normal);
        assert_eq!(psm.watchdog_reset_domains(), 1 << 24);
        psm.write(8, 0x01ff_ffff & !((1 << 2) | (1 << 3)), WriteKind::Normal);
        assert_eq!(psm.watchdog_reset_domains(), 0x01ff_ffff);
    }

    #[test]
    fn proc1_force_off_tracks_set_xor_and_clear_aliases() {
        let mut psm = Psm::default();
        assert_eq!(psm.proc1_transition(), None);
        psm.write(4, 1 << 24, WriteKind::Set);
        assert_eq!(psm.read(4), 1 << 24);
        assert_eq!(psm.proc1_transition(), Some(true));
        assert_eq!(psm.proc1_transition(), None);
        psm.write(4, 1 << 24, WriteKind::Xor);
        assert_eq!(psm.proc1_transition(), Some(false));
        psm.write(4, 1 << 24, WriteKind::Set);
        assert_eq!(psm.proc1_transition(), Some(true));
        psm.write(4, 1 << 24, WriteKind::Clr);
        assert_eq!(psm.proc1_transition(), Some(false));
    }
}
