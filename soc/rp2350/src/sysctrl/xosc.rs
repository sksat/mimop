//! RP2350 XOSC, datasheet §8.5 (STARTUP delay uses 256 crystal cycles per unit).
use crate::timer::SYS_CLK_HZ;
use mimop_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4004_8000;
pub const XOSC_HZ: u64 = 12_000_000;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Xosc {
    ctrl: u32,
    startup: u32,
    count: u32,
    dormant: u32,
    badwrite: bool,
    enabled_at: Option<u64>,
    pub(crate) power: Dormant,
}
use mimop_rp_common::Dormant;
impl Xosc {
    pub fn stable_at(&self) -> Option<u64> {
        let start = self.enabled_at.filter(|_| self.power != Dormant::Xosc)?;
        let cycles = u64::from(self.startup & 0x3fff)
            * 256
            * if self.startup & (1 << 20) != 0 { 4 } else { 1 };
        Some(start.saturating_add(cycles.saturating_mul(SYS_CLK_HZ).div_ceil(XOSC_HZ)))
    }
    pub fn stable(&self, now: u64) -> bool {
        self.stable_at().is_some_and(|t| now >= t)
    }
    pub fn read(&self, offset: u32, now: u64) -> u32 {
        match offset {
            0 => self.ctrl,
            4 => {
                (u32::from(self.stable(now)) << 31)
                    | (u32::from(self.badwrite) << 24)
                    | (u32::from(self.enabled_at.is_some()) << 12)
                    | (self.ctrl & 3)
            }
            8 => self.dormant,
            12 => self.startup,
            16 => self.count,
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind, now: u64) {
        match offset {
            0 => {
                let next = kind.apply(self.ctrl, value) & 0x00ff_ffff;
                let magic = (next >> 12) & 0xfff;
                // The SDK programs FREQ_RANGE before writing ENABLE via SET.
                if magic != 0 && magic != 0xfab && magic != 0xd1e {
                    self.badwrite = true;
                    return;
                }
                if (next & 0xfff == 0 && !matches!(magic, 0xfab | 0xd1e))
                    || (next & 0xfff != 0 && (next & 0xfff > 0xaa3 || next & 0xfff < 0xaa0))
                {
                    self.badwrite = true;
                    return;
                }
                let was_enabled = self.enabled_at.is_some();
                self.ctrl = next;
                if magic == 0xfab && !was_enabled {
                    self.enabled_at = Some(now);
                }
                if magic == 0xd1e {
                    self.enabled_at = None;
                }
            }
            4 => {
                if kind == WriteKind::Normal && value & (1 << 24) != 0 {
                    self.badwrite = false;
                }
            }
            8 => {
                let next = kind.apply(self.dormant, value);
                if next == 0x636f_6d61 {
                    self.power = Dormant::Xosc;
                } else if next == 0x77616b65 {
                    self.power = Dormant::Running;
                    if self.enabled_at.is_some() {
                        self.enabled_at = Some(now);
                    }
                } else {
                    self.badwrite = true;
                }
                self.dormant = next;
            }
            12 => self.startup = kind.apply(self.startup, value) & 0x0010_3fff,
            16 => self.count = kind.apply(self.count, value) & 0xffff,
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enable_with_unspecified_frequency_range_reaches_stable() {
        let mut xosc = Xosc::default();
        xosc.write(0, 0x00fa_b000, WriteKind::Normal, 10);
        assert_eq!(xosc.read(4, 10) & (1 << 24), 0);
        assert_ne!(xosc.read(4, 10) & (1 << 31), 0);
    }
    #[test]
    fn startup_boundary_and_status_write_clear() {
        let mut x = Xosc::default();
        assert_eq!(x.read(0, 0), 0);
        assert_eq!(x.read(4, 0), 0);
        x.write(12, 1, WriteKind::Normal, 0);
        x.write(0, 0x00fa_baa0, WriteKind::Normal, 10);
        assert_eq!(x.stable_at(), Some(3210));
        assert_eq!(x.read(4, 3209) & (1 << 31), 0);
        assert_ne!(x.read(4, 3210) & (1 << 31), 0);
        x.write(4, u32::MAX, WriteKind::Set, 3210);
        assert_ne!(x.read(4, 3210) & (1 << 31), 0);
        x.write(0, 0, WriteKind::Normal, 3210);
        assert_ne!(x.read(4, 3210) & (1 << 24), 0);
        x.write(4, 1 << 24, WriteKind::Normal, 3210);
        assert_eq!(x.read(4, 3210) & (1 << 24), 0);
    }
}
