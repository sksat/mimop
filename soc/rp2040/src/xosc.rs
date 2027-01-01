//! RP2040 crystal oscillator (§2.16 XOSC).

use crate::bus::WriteKind;
use crate::timer::SYS_CLK_HZ;

pub const XOSC_HZ: u64 = 12_000_000;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Xosc {
    ctrl: u32,
    dormant: u32,
    startup: u32,
    count: u32,
    count_start: u64,
    enabled_at: Option<u64>,
    pub(crate) power: Dormant,
}

impl Default for Xosc {
    fn default() -> Self {
        Self {
            ctrl: 0xaa0,
            dormant: 0,
            startup: 0xc4,
            count: 0,
            count_start: 0,
            enabled_at: None,
            power: Dormant::Running,
        }
    }
}

use mimop_rp_common::Dormant;
impl Xosc {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn contains(addr: u32) -> bool {
        (0x4002_4000..0x4002_5000).contains(&addr)
    }
    pub fn stable(&self, now: u64) -> bool {
        self.stable_at().is_some_and(|tick| now >= tick)
    }
    pub fn stable_at(&self) -> Option<u64> {
        let start = self.enabled_at.filter(|_| self.power != Dormant::Xosc)?;
        let cycles = u64::from(self.startup & 0x3fff)
            * 256
            * if self.startup & (1 << 20) != 0 { 4 } else { 1 };
        let ticks = cycles.saturating_mul(SYS_CLK_HZ).div_ceil(XOSC_HZ);
        Some(start.saturating_add(ticks))
    }
    pub fn read(&self, offset: u32, now: u64) -> u32 {
        match offset {
            0 => self.ctrl,
            4 => {
                (u32::from(self.stable(now)) << 31)
                    | (u32::from(self.enabled_at.is_some() && self.power != Dormant::Xosc) << 12)
            }
            8 => self.dormant,
            12 => self.startup,
            0x1c => {
                let elapsed = now.saturating_sub(self.count_start);
                let cycles = elapsed.saturating_mul(XOSC_HZ) / SYS_CLK_HZ;
                self.count.saturating_sub(cycles.min(255) as u32)
            }
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind, now: u64) {
        match offset {
            0 => {
                let next = kind.apply(self.ctrl, value) & 0x00ff_ffff;
                let was_enabled = self.enabled_at.is_some();
                self.ctrl = next;
                match (next >> 12) & 0xfff {
                    0xfab if !was_enabled => {
                        self.enabled_at = Some(now);
                        self.power = Dormant::Running;
                    }
                    0xd1e => self.enabled_at = None,
                    _ => {}
                }
            }
            8 => {
                self.dormant = kind.apply(self.dormant, value);
                match self.dormant {
                    0x636f_6d61 => self.power = Dormant::Xosc,
                    0x7761_6b65 => {
                        self.power = Dormant::Running;
                        if self.enabled_at.is_some() {
                            self.enabled_at = Some(now);
                        }
                    }
                    _ => {}
                }
            }
            12 => self.startup = kind.apply(self.startup, value) & 0x0010_3fff,
            0x1c => {
                self.count = kind.apply(self.read(offset, now), value) & 0xff;
                self.count_start = now;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_only_after_programmed_startup_time() {
        let mut x = Xosc::new();
        assert_eq!(x.read(4, 1_000_000) & (1 << 31), 0);
        x.write(12, 1, WriteKind::Normal, 100);
        x.write(0, 0xfab_aa0, WriteKind::Normal, 100);
        let elapsed = (256 * SYS_CLK_HZ).div_ceil(XOSC_HZ);
        assert_eq!(x.stable_at(), Some(100 + elapsed));
        assert_eq!(x.read(4, 100 + elapsed - 1) & (1 << 31), 0);
        assert_ne!(x.read(4, 100 + elapsed) & (1 << 31), 0);
        x.write(0, 0xd1e_aa0, WriteKind::Normal, 200 + elapsed);
        assert_eq!(x.stable_at(), None);
        assert_eq!(x.read(4, 300 + elapsed) & (1 << 31), 0);
    }

    #[test]
    fn dormant_stops_and_wake_restarts_startup() {
        let mut x = Xosc::new();
        x.write(12, 1, WriteKind::Normal, 0);
        x.write(0, 0xfab_aa0, WriteKind::Normal, 0);
        x.write(8, 0x636f_6d61, WriteKind::Normal, 10_000);
        assert_eq!(x.read(4, 10_000) & (1 << 31), 0);
        x.write(8, 0x7761_6b65, WriteKind::Normal, 11_000);
        assert_eq!(x.read(4, 11_000) & (1 << 31), 0);
        assert_ne!(x.read(4, 14_000) & (1 << 31), 0);
    }
}
