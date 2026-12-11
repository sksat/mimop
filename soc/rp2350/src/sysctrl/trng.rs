//! Deterministic TRNG stand-in, datasheet §12.12. This is not hardware entropy.
//! Register and generator state reset with the TRNG RESETS bit or chip reset.
use essiun_rp_common::write_kind::WriteKind;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Trng {
    regs: Vec<u32>,
    state: u32,
}
impl Default for Trng {
    fn default() -> Self {
        let mut regs = vec![0; 256];
        regs[0x100 / 4] = 15;
        regs[0x130 / 4] = 0xffff;
        Self {
            regs,
            state: 0x243f_6a88,
        }
    }
}
impl Trng {
    fn next_word(&mut self) -> u32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        x
    }
    pub fn read(&mut self, off: u32) -> u32 {
        match off {
            0x114..=0x128 if off & 3 == 0 => self.next_word(),
            0x140 | 0x1b8 => 0,
            _ => self.regs[(off / 4) as usize],
        }
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        let i = (off / 4) as usize;
        match off {
            0x108 => {
                self.regs[0x104 / 4] &= !(value & 0xd);
                if self.regs[0x12c / 4] & 1 != 0 {
                    self.regs[0x104 / 4] |= 1;
                }
            }
            0x12c => {
                self.regs[i] = value & 1;
                if value & 1 != 0 {
                    self.regs[0x104 / 4] |= 1;
                    self.regs[0x110 / 4] = 1;
                }
            }
            0x140 => {
                if value & 1 != 0 {
                    self.regs[0x104 / 4] = 0;
                    self.regs[0x110 / 4] = 0;
                }
            }
            _ => self.regs[i] = kind.apply(self.regs[i], value),
        }
    }
}
impl essiun_core::state::RestoreState for Trng {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_ready_and_replayable() {
        let mut a = Trng::default();
        let mut b = Trng::default();
        for t in [&mut a, &mut b] {
            assert_eq!(t.read(0x100), 15);
            t.write(0x140, 1, WriteKind::Normal);
            assert_eq!(t.read(0x140), 0);
            t.write(0x12c, 1, WriteKind::Normal);
            assert_eq!(t.read(0x104) & 1, 1);
            assert_eq!(t.read(0x1b8), 0);
        }
        assert_eq!(a.read(0x114), b.read(0x114));
        assert_eq!(a.read(0x118), b.read(0x118));
    }
}
