//! Crossbar events at the emulated bus transaction boundary.

use crate::write_kind::WriteKind;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BusCtrl<const NEW: bool> {
    priority: u32,
    ack: bool,
    enabled: bool,
    counts: [u32; 4],
    selectors: [u8; 4],
    tick: u64,
    owner: [u8; 17],
    next: [u8; 17],
    upstream: u32,
    downstream: u32,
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
            next: [0; 17],
            upstream: 0,
            downstream: 0,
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
                    15 - ((address >> 3) as u8 & 1)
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
        self.advance(now);
        let index = port as usize;
        let owner = self.owner[index];
        let contested = owner < 4 && owner != master;
        let rank = |m: u8| {
            (
                self.priority & (1 << (4 * m)) == 0,
                m.wrapping_sub(self.next[index]) & 3,
            )
        };
        let win = owner >= 4 || rank(master) < rank(owner);
        if contested {
            // Side effects retire in issue order. Charge the loser on the following tick.
            let loser = if win { owner } else { master };
            self.stall[loser.min(2) as usize] = now.saturating_add(1);
        }
        if win {
            self.owner[index] = master;
        }
        if self.enabled {
            let access = if NEW { 4 * port + 3 } else { 2 * port + 1 };
            self.event(access);
            if contested {
                self.event(access - 1);
                if NEW {
                    self.wait(port, false);
                }
            }
        }
    }

    fn advance(&mut self, now: u64) {
        if self.tick != now {
            for (next, owner) in self.next.iter_mut().zip(&mut self.owner) {
                if *owner < 4 {
                    *next = (*owner + 1) & 3;
                    *owner = 255;
                }
            }
            self.tick = now;
            self.upstream = 0;
            self.downstream = 0;
        }
    }

    fn event(&mut self, selector: u8) {
        for (&event, count) in self.selectors.iter().zip(&mut self.counts) {
            if event == selector {
                *count = count.saturating_add(1).min(0xffffff);
            }
        }
    }
    fn wait(&mut self, port: u8, downstream: bool) {
        let bit = 1 << port;
        if self.upstream & bit == 0 {
            self.upstream |= bit;
            self.event(4 * port);
        }
        if downstream && self.downstream & bit == 0 {
            self.downstream |= bit;
            self.event(4 * port + 1);
        }
    }
}

impl BusCtrl<true> {
    pub fn xip_wait(&mut self, now: u64, bank: u8) {
        if self.enabled {
            self.advance(now);
            self.wait(15 - (bank & 1), true);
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

#[test]
fn arbitration_rotates_and_stalls_count_once_per_port_cycle() {
    // RP2350 §§2.1.1, 12.15.4, Table 1443. RP2040 §2.1.1.1.
    let mut b = BusCtrl::<true>::default();
    for (off, v) in [(8, 1), (16, 52), (24, 54), (32, 56), (40, 57)] {
        b.write(off, v, WriteKind::Normal);
    }
    for tick in 0..4 {
        for master in 0..3 {
            b.access(tick, master, 0x20000000);
        }
        assert_eq!(b.owner[13], (tick % 3) as u8);
        b.xip_wait(tick, 1);
        b.xip_wait(tick, 1);
    }
    assert_eq!(b.counts, [4, 8, 4, 4]);
    b.access(5, 0, 0x10000008);
    assert_eq!(b.owner[14], 0);
}
