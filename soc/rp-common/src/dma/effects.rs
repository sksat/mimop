use super::*;

// RP2040 §2.5.5 and RP2350 §12.6.8. Keep divider phase across idle gaps
// without adding timer events to the global scheduler.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Effects {
    timers: [u32; 4],
    epoch: [u64; 4],
    sniff: u32,
    data: u32,
    high_next: u8,
    low_next: u8,
    // Cache: recomputed on register writes and restore.
    #[serde(skip)]
    special: u32,
}

fn swap(v: u32, size: u32) -> u32 {
    match size {
        1 => v,
        2 => u32::from((v as u16).swap_bytes()),
        _ => v.swap_bytes(),
    }
}

impl Effects {
    fn accumulate(&mut self, mut v: u32, size: u32) {
        if self.sniff & 512 != 0 {
            v = swap(v, size)
        }
        let mode = (self.sniff >> 5) & 15;
        match mode {
            15 => self.data = self.data.wrapping_add(v),
            14 => self.data = (self.data ^ v.count_ones()) & 1,
            0..=3 => {
                let (shift, poly, mask) = if mode < 2 {
                    (24, 0x04c11db7, u32::MAX)
                } else {
                    (8, 0x1021, 0xffff)
                };
                for mut byte in v.to_le_bytes().into_iter().take(size as usize) {
                    if mode & 1 != 0 {
                        byte = byte.reverse_bits()
                    }
                    self.data ^= u32::from(byte) << shift;
                    for _ in 0..8 {
                        let top = self.data & (0x80 << shift) != 0;
                        self.data <<= 1;
                        if top {
                            self.data ^= poly;
                        }
                    }
                }
                self.data &= mask;
            }
            _ => {}
        }
    }
    pub(super) fn read(&self, off: u32) -> Option<u32> {
        Some(match off {
            0 | 4 | 8 | 12 => self.timers[(off / 4) as usize],
            20 => self.sniff,
            24 => {
                let v = if self.sniff & 1024 != 0 {
                    self.data.reverse_bits()
                } else {
                    self.data
                };
                if self.sniff & 2048 != 0 { !v } else { v }
            }
            _ => return None,
        })
    }
    pub(super) fn write(&mut self, off: u32, value: u32, kind: WriteKind, tick: Tick) -> bool {
        match off {
            0 | 4 | 8 | 12 => {
                let i = (off / 4) as usize;
                self.timers[i] = kind.apply(self.timers[i], value);
                self.epoch[i] = tick.0;
            }
            20 => self.sniff = kind.apply(self.sniff, value) & 0xfff,
            24 => self.data = kind.apply(self.data, value),
            _ => return false,
        }
        true
    }
}

impl<const N: usize> DmaControllerN<N> {
    pub(super) fn classify(&mut self, i: usize) {
        let map = reg_map::<N>();
        let ch = &self.channels[i];
        let mask = (15 << (map.chain_shift - 5))
            | (6 * map.irq_quiet_bit)
            | if N == 16 { 0xa0 } else { 0 };
        let special = ch.ctrl & (mask | 2) != 0 || matches!(ch.treq_sel(), 59..=62) || ch.mode != 0;
        self.effects.special = (self.effects.special & !(1 << i)) | (u32::from(special) << i);
    }

    /// RP2040 §2.5.3. Busy channels waiting for an external request.
    /// Valid until the peripheral changes or that channel is rewritten.
    /// A pacing timer can supply credit independently of the peripherals.
    pub fn waiting_for_dreq(&self, mut asserted: impl FnMut(u8) -> bool) -> Option<u32> {
        if self.effects.timers != [0; 4] {
            return None;
        }
        let mut waiting = 0;
        let mut bits = self.busy_mask;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let n = self.channels[i].treq_sel();
            if n < 59 && !asserted(n) {
                waiting |= 1 << i;
            }
        }
        Some(waiting)
    }

    /// One unpaced contender wins under either priority policy. Keep the
    /// normal commit path so the next grant sees the same priority cursors.
    #[inline]
    pub fn uncontested_transfer(&self, waiting: u32) -> Option<(usize, DmaTransfer)> {
        let mask = self.busy_mask & !waiting;
        if !mask.is_power_of_two() {
            return None;
        }
        let i = mask.trailing_zeros() as usize;
        let ch = &self.channels[i];
        (ch.enabled() && ch.treq_sel() == TREQ_UNPACED).then(|| (i, ch.transfer()))
    }

    /// Only uncontested grants can be combined into a burst.
    pub fn can_burst(&self) -> bool {
        self.busy_mask.is_power_of_two() && self.can_inline()
    }
    /// Recheck on window entry. Configuration writes end a window.
    pub fn can_inline(&self) -> bool {
        self.busy_mask & self.effects.special == 0
    }

    /// RP2040 §2.5.3 and RP2350 §12.6.4. Pulses can accumulate while
    /// arbitration stalls a channel. A fresh sequence discards old credit.
    pub fn sample_timers(&mut self, tick: Tick) {
        let mut bits = self.busy_mask & self.effects.special;
        while bits != 0 {
            let ch = &mut self.channels[bits.trailing_zeros() as usize];
            bits &= bits - 1;
            let i = ch.treq_sel().wrapping_sub(59) as usize;
            if i >= 4 {
                continue;
            }
            let timer = self.effects.timers[i];
            let (x, y) = (u64::from(timer >> 16), u64::from(timer & 65535));
            let elapsed = tick.0.wrapping_sub(self.effects.epoch[i]);
            if x != 0 && y != 0 && (elapsed % y * x) % y + x >= y {
                ch.credit = (ch.credit + 1).min(63);
            }
        }
    }

    /// The channel swap precedes the independent sniffer swap (§2.5.5.2 / §12.6.8.2).
    pub fn process_data(&mut self, i: usize, mut v: u32) -> u32 {
        let ch = &self.channels[i];
        let quiet = reg_map::<N>().irq_quiet_bit;
        if ch.ctrl & (quiet * 2) != 0 {
            v = swap(v, ch.data_size())
        }
        if ch.ctrl & (quiet * 4) != 0 && self.effects.sniff & 31 == 1 | (i as u32) << 1 {
            self.effects.accumulate(v, ch.data_size());
        }
        v
    }

    pub(super) fn select(
        &self,
        mut asserted: impl FnMut(u8) -> bool,
    ) -> Option<(usize, DmaTransfer)> {
        let mut high = 0u32;
        let mut low = 0u32;
        let mut bits = self.busy_mask;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let ch = &self.channels[i];
            if !ch.enabled() {
                continue;
            }
            let ready = match ch.treq_sel() {
                63 => true,
                59..=62 => ch.credit != 0,
                n => asserted(n),
            };
            if ready {
                if ch.ctrl & 2 != 0 {
                    high |= 1 << i
                } else {
                    low |= 1 << i
                }
            }
        }
        // One pass over high-priority channels, then one low-priority grant.
        let rest = high & (u32::MAX << self.effects.high_next);
        let mask = if rest != 0 {
            rest
        } else if low != 0 {
            let tail = low & (u32::MAX << self.effects.low_next);
            if tail != 0 { tail } else { low }
        } else {
            high
        };
        if mask == 0 {
            return None;
        }
        let i = mask.trailing_zeros() as usize;
        Some((i, self.channels[i].transfer()))
    }

    pub(super) fn extended_commit(&mut self, i: usize) {
        let ch = &mut self.channels[i];
        if ch.ctrl & 2 != 0 {
            self.effects.high_next = i as u8 + 1
        } else {
            self.effects.high_next = 0;
            self.effects.low_next = i as u8 + 1;
        }
        ch.credit = ch.credit.saturating_sub(1);
        // RP2350 §12.6.2.1 reserves the fourth increment encoding for stride two.
        let map = reg_map::<N>();
        let ring = ch.ctrl >> (map.chain_shift - 5);
        let size = ch.data_size();
        let advance = |addr: u32, inc: bool, rev: u32, write: bool| {
            let delta = match (inc, N == 16 && ch.ctrl & rev != 0) {
                (true, false) => size,
                (true, true) => size.wrapping_neg(),
                (false, true) => 2 * size,
                _ => 0,
            };
            let mask = if ring & 15 != 0 && (ring & 16 != 0) == write {
                (1 << (ring & 15)) - 1
            } else {
                u32::MAX
            };
            (addr & !mask) | (addr.wrapping_add(delta) & mask)
        };
        ch.read_addr = advance(ch.read_addr, ch.incr_read(), 32, false);
        ch.write_addr = advance(ch.write_addr, ch.incr_write(), 128, true);
        self.last_writer = Some(i as u8);
        if ch.mode != 15 {
            ch.remaining -= 1;
            if ch.remaining == 0 {
                self.finish_channel(i, true)
            }
        }
    }
    pub(super) fn valid_effects(&self) -> bool {
        usize::from(self.effects.high_next) <= N
            && usize::from(self.effects.low_next) <= N
            && self.channels.iter().all(|c| c.credit <= 63 && c.mode <= 15)
    }
}
