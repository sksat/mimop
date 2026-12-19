//! ROSC registers, datasheet §8.3. The PSM starts ROSC before releasing the cores.
//! RANDOMBIT is deterministic and must not be used as entropy.
use essiun_rp_common::write_kind::WriteKind;
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rosc {
    regs: Vec<u32>,
    rng: u32,
}
impl Default for Rosc {
    fn default() -> Self {
        let mut regs = vec![0; 256];
        regs[0] = 0xaa0;
        regs[1] = 0x88;
        regs[3] = 0x3f04_b16d;
        regs[6] = 8;
        Self {
            regs,
            rng: 0x9e37_79b9,
        }
    }
}
impl Rosc {
    pub fn read(&mut self, off: u32) -> u32 {
        match off {
            0x1c => {
                let enabled = self.regs[0] & 0x00ff_f000 == 0x00fa_b000 || self.regs[0] == 0xaa0;
                self.regs[7] | if enabled { 0x8001_1000 } else { 0 }
            }
            0x20 => {
                self.rng ^= self.rng << 13;
                self.rng ^= self.rng >> 17;
                self.rng ^= self.rng << 5;
                self.rng & 1
            }
            _ => self.regs[(off / 4) as usize],
        }
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        let i = (off / 4) as usize;
        let next = kind.apply(self.regs[i], value);
        match off {
            // §8.3: a bad drive-strength password clears the drives and
            // latches BADWRITE. Only that status bit is software-clearable.
            4 | 8 if next >> 16 != 0x9696 => {
                self.regs[i] = 0;
                self.regs[7] |= 1 << 24;
            }
            0x1c => self.regs[i] &= !(value & (1 << 24)),
            0x20 => {}
            _ => self.regs[i] = next,
        }
    }
}
impl essiun_core::state::RestoreState for Rosc {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_and_randombit_replay() {
        let mut a = Rosc::default();
        let mut b = Rosc::default();
        assert_eq!(a.read(0), 0xaa0);
        assert_ne!(a.read(0x1c) & 0x8000_0000, 0);
        for _ in 0..16 {
            assert_eq!(a.read(0x20), b.read(0x20));
        }
    }
}
