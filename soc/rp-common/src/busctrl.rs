//! Crossbar events at the emulated bus transaction boundary.

use crate::write_kind::WriteKind;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gated_saturating_counters() {
        // RP2350 §12.15.4, Tables 1440–1443.
        let mut b = BusCtrl::<true>::default();
        b.write(16, 55, WriteKind::Normal);
        b.write(24, 54, WriteKind::Normal);
        b.access(0, 0, 0x20000000);
        assert_eq!(b.read(12), 0);
        b.write(8, 1, WriteKind::Normal);
        b.counts[0] = 0xfffffe;
        b.access(1, 0, 0x20000000);
        b.write(0, 16, WriteKind::Normal);
        b.access(1, 1, 0x20000000);
        assert_eq!(b.owner[13], 1);
        assert!(b.stalled(0, 2));
        assert_eq!(b.read(12), 0xffffff);
        assert_eq!(b.read(20), 1);
        b.write(12, 0, WriteKind::Clr);
        assert_eq!(b.read(12), 0);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BusCtrl<const NEW: bool> {
    priority: u32,
    ack: bool,
    enabled: bool,
    counts: [u32; 4],
    selectors: [u8; 4],
    tick: u64,
    owner: [u8; 17],
    stall: [u64; 3],
}
impl<const NEW: bool> Default for BusCtrl<NEW> {
    fn default() -> Self {
        Self {
            priority: 0,
            ack: false,
            enabled: false,
            counts: [0; 4],
            selectors: [31; 4],
            tick: 0,
            owner: [255; 17],
            stall: [0; 3],
        }
    }
}
impl<const NEW: bool> BusCtrl<NEW> {
    pub fn active(&self) -> bool {
        self.enabled || self.priority != 0
    }
    pub fn stalled(&self, master: usize, now: u64) -> bool {
        now != 0 && self.stall[master] == now
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0 => self.priority,
            4 => self.ack as u32,
            8 if NEW => self.enabled as u32,
            _ => {
                let offset = off.wrapping_sub(if NEW { 12 } else { 8 });
                let i = (offset / 8) as usize;
                if i >= 4 {
                    0
                } else if offset & 4 != 0 {
                    self.selectors[i] as u32
                } else {
                    self.counts[i]
                }
            }
        }
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        let v = kind.apply(self.read(off), value);
        match off {
            0 => {
                self.priority = v & 0x1111;
                self.ack = true;
            }
            4 => (),
            8 if NEW => self.enabled = v & 1 != 0,
            _ => {
                let offset = off.wrapping_sub(if NEW { 12 } else { 8 });
                let i = (offset / 8) as usize;
                if i >= 4 {
                    return;
                }
                if offset & 4 != 0 {
                    self.selectors[i] = v as u8 & if NEW { 127 } else { 31 };
                    if !NEW {
                        self.enabled = self.selectors.iter().any(|s| *s < 20);
                    }
                } else {
                    self.counts[i] = 0
                }
            }
        }
    }
    #[cold]
    pub fn access(&mut self, now: u64, master: u8, address: u32) {
        if !self.active() || master >= 4 {
            return;
        }
        let port = match address >> 28 {
            0 => {
                if NEW {
                    16
                } else {
                    9
                }
            }
            1 => {
                if NEW {
                    15 - master.min(1)
                } else {
                    8
                }
            }
            2 => {
                let Some(bank) = sram_bank::<NEW>(address) else {
                    return;
                };
                if NEW { 13 - bank } else { 7 - bank }
            }
            4 => {
                if NEW {
                    2
                } else {
                    0
                }
            }
            5 => {
                if NEW {
                    3
                } else {
                    1
                }
            }
            13 if NEW && master < 2 => 1 - master,
            _ => return,
        };
        if self.tick != now {
            self.owner.fill(255);
            self.tick = now;
        }
        let owner = &mut self.owner[port as usize];
        let contested = *owner < 4 && *owner != master;
        let high = |m: u8| self.priority & (1 << (4 * m)) != 0;
        // Side effects retire in issue order. Charge the losing port on the next tick.
        if contested && high(master) != high(*owner) {
            let loser = if high(master) { *owner } else { master };
            self.stall[loser.min(2) as usize] = now.saturating_add(1);
        }
        if *owner >= 4 || high(master) && !high(*owner) {
            *owner = master;
        }
        if !self.enabled {
            return;
        }
        let access = if NEW { 4 * port + 3 } else { 2 * port + 1 };
        for (&event, count) in self.selectors.iter().zip(&mut self.counts) {
            if event == access || contested && (event == access - 1 || NEW && event == access - 3) {
                *count = count.saturating_add(1).min(0xffffff);
            }
        }
    }
}

pub fn sram_bank<const NEW: bool>(a: u32) -> Option<u8> {
    match a {
        0x20000000..=0x2003ffff => Some((a >> 2) as u8 & 3),
        0x20040000..=0x2007ffff if NEW => Some(4 + ((a >> 2) as u8 & 3)),
        0x20080000..=0x20081fff if NEW => Some(8 + ((a >> 12) as u8 & 1)),
        0x20040000..=0x20041fff if !NEW => Some(4 + ((a >> 12) as u8 & 1)),
        0x21000000..=0x2103ffff if !NEW => Some((a >> 16) as u8 & 3),
        _ => None,
    }
}
