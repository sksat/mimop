//! RP2350 TICKS generators, datasheet §8.7.
use essiun_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4010_8000;
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ticks {
    ctrl: [u32; 6],
    cycles: [u32; 6],
}
impl Ticks {
    pub fn running(&self, index: usize) -> bool {
        self.ctrl[index] & 1 != 0
    }
    pub fn read(&self, offset: u32) -> u32 {
        if offset >= 0x48 {
            return 0;
        }
        let i = (offset / 12) as usize;
        match offset % 12 {
            0 => self.ctrl[i] | (u32::from(self.running(i)) << 1),
            4 | 8 => self.cycles[i],
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        if offset >= 0x48 {
            return;
        }
        let i = (offset / 12) as usize;
        match offset % 12 {
            0 => self.ctrl[i] = kind.apply(self.ctrl[i], value) & 1,
            4 => self.cycles[i] = kind.apply(self.cycles[i], value) & 0x1ff,
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn six_generators_running_ro_and_aliases() {
        let mut t = Ticks::default();
        for i in 0..6 {
            assert_eq!(t.read(i * 12), 0);
        }
        t.write(28, 0x3ff, WriteKind::Normal);
        t.write(24, 3, WriteKind::Normal);
        assert_eq!(t.read(24), 3);
        assert_eq!(t.read(28), 0x1ff);
        assert_eq!(t.read(32), 0x1ff);
        t.write(32, 0, WriteKind::Normal);
        t.write(24, 2, WriteKind::Clr);
        assert_eq!(t.read(24), 3);
        t.write(24, 1, WriteKind::Xor);
        assert_eq!(t.read(24), 0);
    }
}
