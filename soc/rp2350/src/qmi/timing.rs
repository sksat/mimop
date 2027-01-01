//! QMI serial bus occupancy in system clock cycles.
use serde::{Deserialize, Serialize};

fn clocks(fmt: u32, bytes: u32, continuation: bool) -> u64 {
    let dtr = (fmt >> 28) & 1;
    let phase = |bits: u32, shift: u32| bits >> ((fmt >> shift) & 3);
    let data = phase(bytes * 8, 8);
    if continuation {
        return data.into();
    }
    let prefix = phase((fmt >> 12 & 1) * 8, 0);
    let suffix = phase((fmt >> 14 & 3) * 4, 4);
    let dummy = phase((fmt >> 16 & 7) * 4, 6);
    u64::from(((prefix + dummy) << dtr) + phase(24, 2) + suffix + data)
}

pub(super) fn divider(v: u32) -> u64 {
    match v & 255 {
        0 => 256,
        d => d.into(),
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Timing {
    pub done: u64,
    next: u32,
    write: bool,
    expiry: u64,
    limit: u64,
    release: u64,
    deselect: u64,
    pub resume: [u64; 3],
    pub port: [u8; 3],
    pub direct: Option<Direct>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) struct Direct {
    pub end: u64,
    pub word: u32,
    pub last: bool,
}

impl Timing {
    pub fn transfer(
        &mut self,
        now: u64,
        address: u32,
        bytes: u32,
        write: bool,
        cfg: u32,
        fmt: u32,
    ) {
        let div = divider(cfg);
        let period = div << ((fmt >> 28) & 1);
        let half = period.div_ceil(2);
        let mut start = now.max(self.done);
        let append = start < self.expiry && self.next == address && self.write == write;
        if !append {
            let release = self.release.max(start.min(self.expiry));
            start = start.max(release.saturating_add(self.deselect));
            let max = u64::from(cfg >> 17 & 63) * 64;
            self.limit = if max == 0 {
                u64::MAX
            } else {
                start.saturating_add(max)
            };
            start = start.saturating_add(u64::from(cfg >> 25 & 1));
        }
        let falling = start.saturating_add(clocks(fmt, bytes, append) * div);
        let sampled = falling
            .saturating_sub(period / 2)
            .saturating_add(u64::from(cfg >> 8 & 7).div_ceil(2) + 2);
        self.done = if write { falling } else { falling.max(sampled) };
        self.next = address.wrapping_add(bytes);
        self.write = write;
        let page = [0, 256, 1024, 4096][(cfg >> 28 & 3) as usize];
        let cooldown = u64::from(cfg >> 30) * 64;
        self.expiry = if cooldown == 0
            || (page != 0 && self.next.is_multiple_of(page))
            || self.next >> 24 != address >> 24
        {
            0
        } else {
            falling.saturating_add(half + cooldown).min(self.limit)
        };
        self.release = self
            .done
            .saturating_add(1 + u64::from(cfg >> 23 & 3))
            .max(falling.saturating_add(half));
        self.deselect = half + u64::from(cfg >> 12 & 31);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// RP2350 §12.14 Tables 1406–7. Suffix and address use both edges in DTR.
    #[test]
    fn formats() {
        let quad = 0x1000 | 0x8000 | 4 << 16 | 0x2a8;
        assert_eq!(clocks(0x1000, 8, false), 96);
        assert_eq!(clocks(quad, 8, false), 36);
        assert_eq!(clocks(quad | 1 << 28, 8, false), 48);
        assert_eq!(clocks(quad | 1 << 28, 8, true), 16);
        assert_eq!(clocks(quad & !0x1000, 8, false), 28);
    }

    /// RP2350 §12.14 M0_TIMING. A page break ends continuation even within COOLDOWN.
    #[test]
    fn burst_restore() {
        let mut t = Timing::default();
        let cfg = 0x50000004;
        t.transfer(0, 0xf0, 8, false, cfg, 0x1000);
        assert_eq!(t.done, 384);
        let mut t: Timing = postcard::from_bytes(&postcard::to_allocvec(&t).unwrap()).unwrap();
        t.transfer(384, 0xf8, 8, false, cfg, 0x1000);
        assert_eq!(t.done, 640);
        t.transfer(640, 0x100, 8, false, cfg, 0x1000);
        assert_eq!(t.done, 1028);
    }

    /// RP2350 Table 1406. A late RX sample extends hold. A transfer may overrun MAX_SELECT.
    #[test]
    fn sample_hold_and_select_limits() {
        let mut t = Timing::default();
        let cfg = 1 << 30 | 1 << 25 | 3 << 23 | 1 << 17 | 5 << 12 | 7 << 8 | 2;
        t.transfer(0, 0, 4, false, cfg, 0x1000);
        assert_eq!(t.done, 134);
        assert_eq!(t.release, 138);
        assert_eq!(t.deselect, 6);
        t.transfer(134, 4, 4, false, cfg, 0x1000);
        assert_eq!(t.done, 278);
        assert_eq!(divider(0), 256);
    }

    /// RP2350 Tables 1407 and 1409. Widths are independent even for DTR commands.
    #[test]
    fn independent_widths() {
        for code in 0..243 {
            let mut encoding = code;
            let mut lanes = [0; 5];
            let mut fmt = 0x71000 | 0x8000;
            for (phase, lane) in lanes.iter_mut().enumerate() {
                *lane = 1 << (encoding % 3);
                fmt |= (encoding % 3) << (2 * phase);
                encoding /= 3;
            }
            let single = 8 / lanes[0] + 28 / lanes[3];
            let both = 24 / lanes[1] + 8 / lanes[2] + 32 / lanes[4];
            for dtr in 0..2 {
                assert_eq!(clocks(fmt | dtr << 28, 4, false), (single << dtr) + both);
                assert_eq!(clocks(fmt | dtr << 28, 4, true), 32 / lanes[4]);
            }
        }
    }
}
