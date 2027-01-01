//! RM0383 §12.3.2. Unfold both slopes into one monotonically advancing phase.
use super::{Tim, TimInstance, reg::*};

impl<I: TimInstance> Tim<I> {
    pub(super) fn boundary(&self) -> u64 {
        let cnt = u64::from(self.get(CNT));
        let arr = u64::from(self.active_arr);
        match self.get(CR1) & 0x70 {
            16 => cnt + 1,
            _ if self.get(CR1) & 16 != 0 => {
                if cnt == 0 {
                    arr
                } else {
                    cnt
                }
            }
            _ if cnt >= arr => arr,
            _ => arr - cnt,
        }
    }

    // Distances to the next ascending and descending matches. A turnaround
    // belongs to the slope that reached it.
    pub(super) fn matches_in_cycle(&self, i: usize) -> [Option<u64>; 2] {
        let arr = u64::from(self.active_arr);
        let c = u64::from(self.compare_value(i));
        let cnt = u64::from(self.get(CNT));
        if self.get(CR1) & 0x60 == 0 {
            return [
                None,
                Some(if c < cnt {
                    cnt - c
                } else if c <= arr {
                    cnt + 1 + arr - c
                } else {
                    cnt + 1
                }),
            ];
        }
        let down = self.get(CR1) & 16 != 0;
        let edge = self.boundary();
        let c = c.min(arr);
        let up_hit = if !down && c > cnt {
            c - cnt
        } else {
            edge + if down { 0 } else { arr } + c
        };
        let down_hit = if down && c < cnt {
            cnt - c
        } else {
            edge + if down { arr } else { 0 } + arr - c
        };
        [(c != 0).then_some(up_hit), (c != arr).then_some(down_hit)]
    }

    pub(super) fn directional_compare(&self, i: usize) -> Option<u64> {
        let cms = self.get(CR1) >> 5 & 3;
        let [up, down] = self.matches_in_cycle(i);
        match cms {
            1 => down,
            2 => up,
            _ => up.into_iter().chain(down).min(),
        }
    }

    pub(super) fn advance_directional(&mut self, mut steps: u64) {
        while steps > 0 && self.active_arr != 0 && self.get(CR1) & 1 != 0 {
            let cr = self.get(CR1);
            let arr = u64::from(self.active_arr);
            let center = cr & 0x60 != 0;
            let span = if center { arr } else { arr + 1 };
            let cycle = if center { arr * 2 } else { span };
            let edge = self.boundary();
            let take = if self.preload_pending() || cr & 10 == 8 {
                steps.min(self.steps_to_update())
            } else {
                steps
            };
            steps -= take;
            if self.six_channels() {
                for ch in 4..6 {
                    let flag = self.directional_compare(ch).is_some_and(|d| d <= take);
                    let hits = self
                        .matches_in_cycle(ch)
                        .into_iter()
                        .flatten()
                        .filter(|&d| d <= take && self.compare_value(ch) <= self.active_arr)
                        .map(|d| 1 + (take - d) / cycle)
                        .sum();
                    self.extra_hits(ch, hits, flag);
                }
            }
            for i in 0..self.id.capabilities().channels as usize {
                if self.compare_mask & (1 << i) == 0 {
                    continue;
                }
                if self.directional_compare(i).is_some_and(|d| d <= take) {
                    self.set(SR, self.get(SR) | (2 << i));
                }
                if self.stateful_ocref_mask & (1 << i) != 0 && self.active_ccr[i] <= self.active_arr
                {
                    let hits: u64 = self
                        .matches_in_cycle(i)
                        .into_iter()
                        .flatten()
                        .filter(|&d| d <= take)
                        .map(|d| 1 + (take - d) / cycle)
                        .sum();
                    if hits != 0 && (hits % 2 != 0 || self.channel_mode(i) != 3) {
                        self.compare_reference(i);
                    }
                }
            }
            let mut down = cr & 16 != 0;
            if take < edge {
                let cnt = self.get(CNT);
                self.set(
                    CNT,
                    if down {
                        cnt.wrapping_sub(take as u32)
                    } else {
                        cnt + take as u32
                    },
                );
                break;
            }
            let turns = 1 + (take - edge) / span;
            let tail = (take - edge) % span;
            if cr & 2 == 0 {
                if turns > u64::from(self.repetition) {
                    let rest = turns - u64::from(self.repetition) - 1;
                    self.repetition = 0;
                    self.update(false);
                    self.repetition -= (rest % (u64::from(self.repetition) + 1)) as u32;
                } else {
                    self.repetition -= turns as u32;
                }
            }
            if center && turns % 2 != 0 {
                down = !down;
                self.set(CR1, self.get(CR1) ^ 16);
            }
            self.set(
                CNT,
                if down {
                    self.active_arr - tail as u32
                } else {
                    tail as u32
                },
            );
        }
    }
}
