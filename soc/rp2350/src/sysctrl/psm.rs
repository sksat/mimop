//! RP2350 PSM register block.

use mimop_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4001_8000;
/// PROC_COLD, PROC0 and PROC1.
pub(super) const PSM_PROCESSORS: u32 = 1 | 3 << 23;

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Psm {
    regs: [u32; 3],
    proc1_held: bool,
}

impl Psm {
    pub fn held(&self) -> u32 {
        0x01ffffff & self.regs[1].isolate_lowest_one().wrapping_neg()
    }
    /// Blocks in reset, as the clock gates that stop the same accesses.
    pub(crate) fn held_gates(&self) -> u64 {
        let held = self.held();
        if held == 0 {
            return 0;
        }
        crate::system::gate::STAGES
            .iter()
            .enumerate()
            .filter(|&(i, _)| held & 2 << i != 0)
            .fold(0, |gates, (_, &bit)| {
                gates | 1u64.checked_shl(bit.into()).unwrap_or(0)
            })
    }
    pub fn proc1_transition(&mut self) -> Option<bool> {
        let held = self.held() != 0;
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
            0x01ff_ffff & !(selected.isolate_lowest_one() - 1)
        }
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0..=8 => self.regs[(off / 4) as usize],
            0xc => 0x01ff_ffff & !self.held(),
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind) {
        if off <= 8 {
            let r = &mut self.regs[(off / 4) as usize];
            *r = kind.apply(*r, val) & 0x01ff_ffff;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn force_off_holds_later_stages_on_production_parts() {
        // RP2350 §§7.4.1–2.
        let mut p = Psm::default();
        p.write(4, 1 << 21, WriteKind::Set);
        p.write(0, u32::MAX, WriteKind::Set);
        assert_eq!(p.read(12), 0x1fffff);
        assert_eq!(p.proc1_transition(), Some(true));
        p.write(4, 1 << 21, WriteKind::Clr);
        assert_eq!(p.proc1_transition(), Some(false));
    }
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
