//! Processor-side pad sampling and memory retention.

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Retention {
    ready: [u64; 13],
    pub until: u64,
}
impl Retention {
    pub fn write(&mut self, old: u32, new: u32, now: u64) {
        // Both nominal clock rates round 20 ns up to three ticks.
        for (i, r) in self.ready.iter_mut().enumerate() {
            if (old ^ new) & (1 << i) != 0 {
                *r = if new & (1 << i) != 0 {
                    u64::MAX
                } else {
                    now.saturating_add(3)
                };
            }
        }
        self.until = *self.ready.iter().max().unwrap();
    }
    #[cold]
    pub fn blocked<const NEW: bool>(&self, address: u32, now: u64) -> bool {
        let bit = match address {
            0..=0x7fff => {
                if NEW {
                    11
                } else {
                    7
                }
            }
            0x50100000..=0x50100fff => {
                if NEW {
                    10
                } else {
                    6
                }
            }
            0x400e0000..=0x400e0fff if NEW => 12,
            _ => match crate::busctrl::sram_bank::<NEW>(address) {
                Some(b) => b,
                None => return false,
            },
        };
        self.ready[bit as usize] > now
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Synchronizer {
    tick: u64,
    /// Levels of the pins in `changed`, one and two samples ago.
    before: u64,
    last: u64,
    changed: u64,
}
impl Synchronizer {
    pub fn edge(&mut self, now: u64, old: u64, new: u64) {
        if old == new {
            return;
        }
        if now < self.tick {
            // An edge that comes in after later ones on other pins.
            if self.tick - now == 1 {
                let first = (old ^ new) & !self.changed;
                self.before = (self.before & !first) | (old & first);
                self.last = (self.last & !first) | (new & first);
                self.changed |= first;
            }
            return;
        }
        if now != self.tick {
            let before = self.sample(now, old, 0);
            self.changed = before ^ old;
            self.before = before & self.changed;
            self.last = old & self.changed;
            self.tick = now;
        }
        // The initial sample may be high. Keep the first level across same-tick edges.
        let first = (old ^ new) & !self.changed;
        self.before = (self.before & !first) | (old & first);
        self.last = (self.last & !first) | (old & first);
        self.changed |= old ^ new;
    }
    /// Whether samples from `now` on are the live levels until the next [`Self::edge`].
    pub fn settled(&self, now: u64) -> bool {
        now.saturating_sub(self.tick) >= 2
    }
    pub fn sample(&self, now: u64, live: u64, bypass: u64) -> u64 {
        let held = match now.saturating_sub(self.tick) {
            0 => self.before,
            1 => self.last,
            _ => return live,
        };
        live ^ ((held ^ live) & self.changed & !bypass)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_late_edge_keeps_those_after_it() {
        let (a, b) = (1, 2);
        let mut in_order = Synchronizer::default();
        in_order.edge(60, 0, a);
        in_order.edge(61, a, a | b);
        let mut late = Synchronizer::default();
        late.edge(61, 0, b);
        late.edge(60, b, a | b);
        for tick in 61..65 {
            let sampled = [&in_order, &late].map(|s| s.sample(tick, a | b, 0));
            assert_eq!(sampled[0], sampled[1], "tick {tick}");
        }
    }
    #[test]
    fn memory_retains_but_requires_twenty_ns_to_wake() {
        // RP2040 §2.21 and RP2350 §12.15.2, MEMPOWERDOWN.
        let mut m = Retention::default();
        m.write(0, 2, 0);
        assert!(m.blocked::<true>(0x20000004, 1));
        assert!(!m.blocked::<false>(0x20000000, 1));
        m.write(2, 0, 10);
        assert!(m.blocked::<false>(0x20000004, 12));
        assert!(!m.blocked::<true>(0x20000004, 13));
    }
}
