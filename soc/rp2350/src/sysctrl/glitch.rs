//! GLITCH_DETECTOR control, datasheet §10.8. Chip reset clears the detector.
use essiun_rp_common::write_kind::WriteKind;
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Glitch {
    regs: [u32; 6],
}
impl Default for Glitch {
    fn default() -> Self {
        Self {
            regs: [0x5bad, 0, 0, 0, 0, 0],
        }
    }
}
impl Glitch {
    pub fn read(&self, off: u32) -> u32 {
        self.regs[(off / 4) as usize]
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        let i = (off / 4) as usize;
        if off == 0x10 {
            self.regs[i] &= !value;
        } else if off == 0x14 {
            self.regs[0x10 / 4] |= value & 0xf;
        } else {
            self.regs[i] = kind.apply(self.regs[i], value);
        }
    }
}
impl essiun_core::state::RestoreState for Glitch {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_arm_and_trigger_clear() {
        let mut g = Glitch::default();
        assert_eq!(g.read(0), 0x5bad);
        g.write(0, 0, WriteKind::Normal);
        assert_eq!(g.read(0), 0);
        g.write(0x14, 1, WriteKind::Normal);
        assert_eq!(g.read(0x10) & 1, 1);
        g.write(0x10, 1, WriteKind::Normal);
        assert_eq!(g.read(0x10) & 1, 0);
    }

    #[test]
    fn forced_triggers_set_each_detector_status_bit() {
        let mut g = Glitch::default();
        g.write(0x14, 0b1010, WriteKind::Normal);
        assert_eq!(g.read(0x10), 0b1010);
    }
}
