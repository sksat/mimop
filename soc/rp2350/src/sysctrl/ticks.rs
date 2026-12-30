//! RP2350 TICKS generators, datasheet §8.7.
use crate::timer::SYS_CLK_HZ;
use mimop_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4010_8000;
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Ticks {
    ctrl: [u32; 6],
    cycles: [u32; 6],
    rebased_at: [u64; 6],
}
impl Ticks {
    pub(crate) fn defer(&mut self, n: u64) {
        for t in &mut self.rebased_at {
            *t = t.saturating_add(n);
        }
    }
    pub fn running(&self, index: usize) -> bool {
        self.ctrl[index] & 1 != 0
    }
    pub fn cycles(&self, index: usize) -> u32 {
        self.cycles[index]
    }
    pub fn rebase_all(&mut self, now: u64) {
        self.rebased_at = [now; 6];
    }
    pub fn read(&self, offset: u32, now: u64, clk_ref_hz: Option<u64>) -> u32 {
        if offset >= 0x48 {
            return 0;
        }
        let i = (offset / 12) as usize;
        match offset % 12 {
            0 => self.ctrl[i] | (u32::from(self.running(i)) << 1),
            4 => self.cycles[i],
            8 => {
                let cycles = u64::from(self.cycles[i]);
                let Some(hz) = clk_ref_hz else {
                    return self.cycles[i];
                };
                if !self.running(i) || cycles == 0 {
                    return self.cycles[i];
                }
                let elapsed_ref = (u128::from(now.saturating_sub(self.rebased_at[i]))
                    * u128::from(hz))
                    / u128::from(SYS_CLK_HZ);
                (cycles - (elapsed_ref % u128::from(cycles)) as u64) as u32
            }
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind, now: u64) {
        if offset >= 0x48 {
            return;
        }
        let i = (offset / 12) as usize;
        match offset % 12 {
            0 => {
                let was_running = self.running(i);
                self.ctrl[i] = kind.apply(self.ctrl[i], value) & 1;
                if !was_running && self.running(i) {
                    self.rebased_at[i] = now;
                }
            }
            4 => {
                self.cycles[i] = kind.apply(self.cycles[i], value) & 0x1ff;
                if self.running(i) {
                    self.rebased_at[i] = now;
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
    fn six_generators_running_ro_and_aliases() {
        let mut t = Ticks::default();
        for i in 0..6 {
            assert_eq!(t.read(i * 12, 0, Some(12_000_000)), 0);
        }
        t.write(28, 0x3ff, WriteKind::Normal, 0);
        t.write(24, 3, WriteKind::Normal, 0);
        assert_eq!(t.read(24, 0, Some(12_000_000)), 3);
        assert_eq!(t.read(28, 0, Some(12_000_000)), 0x1ff);
        assert_eq!(t.read(32, 0, Some(12_000_000)), 0x1ff);
        t.write(32, 0, WriteKind::Normal, 0);
        t.write(24, 2, WriteKind::Clr, 0);
        assert_eq!(t.read(24, 0, Some(12_000_000)), 3);
        t.write(24, 1, WriteKind::Xor, 0);
        assert_eq!(t.read(24, 0, Some(12_000_000)), 0);
    }

    #[test]
    fn count_is_live_and_rebases_on_cycles_and_clk_ref() {
        let mut t = Ticks::default();
        let hz = Some(12_000_000);
        t.write(4, 12, WriteKind::Normal, 0);
        t.write(0, 1, WriteKind::Normal, 0);
        assert_eq!(t.read(8, 0, hz) & 0x1ff, 12);
        assert_eq!(t.read(8, 75, hz) & 0x1ff, 6);
        assert_eq!(t.read(8, 150, hz) & 0x1ff, 12);
        assert_eq!(t.read(8, 75, None) & 0x1ff, 12);
        t.write(4, 8, WriteKind::Normal, 75);
        assert_eq!(t.read(8, 125, hz) & 0x1ff, 4);
        t.rebase_all(125);
        assert_eq!(t.read(8, 175, hz) & 0x1ff, 4);
        t.write(0, 1, WriteKind::Clr, 175);
        assert_eq!(t.read(8, 1000, hz) & 0x1ff, 8);
    }
}
