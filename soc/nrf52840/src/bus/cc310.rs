use super::register;
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Host {
    enabled: u32,
    rng: Entropy,
    unmasked: u32,
    pending: u32,
    key: u32,
    locked: bool,
    lifecycle: Option<u32>,
    written: u8,
}
impl Host {
    pub fn valid(&self) -> bool {
        self.enabled <= 1
            && self.key <= 2
            && matches!(self.lifecycle, None | Some(0 | 2))
            && self.written <= 15
    }
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match (o, w) {
            (0x500, _) => register(&mut self.enabled, w, 1),
            _ if self.enabled == 0 => None,
            (0x1a00, None) => Some(self.pending),
            (0x1a04, _) => {
                if let Some(v) = w {
                    self.unmasked = !v & 0x1ffffff;
                }
                Some(!self.unmasked & 0x1ffffff)
            }
            (0x1a08, Some(v)) => {
                self.pending &= !v;
                Some(0)
            }
            (0x1100..=0x11ff, _) => self.rng.access(o, w),
            (0x1a38, _) => register(&mut self.key, w, 2),
            (0x1a4c, None | Some(0 | 1)) => {
                self.locked |= w == Some(1);
                Some(self.locked.into())
            }
            (0x1a50, None) => Some((self.written == 15).into()),
            // Only validity is observable. Keep key material out of snapshots.
            (0x1a50..=0x1a5c, Some(_)) if self.lifecycle.is_some() => {
                self.written |= 1 << ((o - 0x1a50) / 4);
                Some(0)
            }
            (0x1a60, Some(v @ (0 | 2))) => {
                self.lifecycle.get_or_insert(v);
                Some(0)
            }
            (0x1a60, None) => Some(self.lifecycle.map_or(2, |v| v | 256)),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Entropy {
    clock: u32,
    source: u32,
    oscillator: u32,
    period: u32,
    mask: u32,
    status: u32,
    data: Option<[u32; 6]>,
}
impl Default for Entropy {
    fn default() -> Self {
        Self {
            clock: 0,
            source: 0,
            oscillator: 0,
            period: 65535,
            mask: 63,
            status: 0,
            data: None,
        }
    }
}
impl Entropy {
    fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match (o, w) {
            (0x1100, _) => register(&mut self.mask, w, 63),
            (0x1104, None) => Some(self.status),
            (0x1108, Some(v)) => {
                self.status &= !v;
                Some(0)
            }
            (0x110c, _) => register(&mut self.oscillator, w, 3),
            (0x1110, None) => Some(self.data.is_some().into()),
            (0x1114..=0x1128, None) => Some(self.data?[(o as usize - 0x1114) / 4]),
            (0x112c, _) => register(&mut self.source, w, 1),
            (0x1130, _) => register(&mut self.period, w, !0),
            (0x1140, Some(1)) => {
                *self = Self::default();
                Some(0)
            }
            (0x11b8, None) => Some(self.clock & self.source),
            (0x11c4, Some(_)) => register(&mut self.clock, w, 1),
            _ => None,
        }
    }
}
impl Host {
    pub fn irq(&self) -> bool {
        self.enabled != 0 && self.pending & self.unmasked != 0
    }
}
impl super::Bus {
    /// Active oscillator and sample interval in CPU clocks for the external noise source.
    pub fn cc310_sampling(&self) -> Option<(u32, u32)> {
        let r = &self.cc310.rng;
        (self.cc310.enabled & r.clock & r.source != 0).then_some((r.oscillator, r.period))
    }
    /// Inject a completed 192-bit entropy collection, low word first.
    pub fn supply_cc310_entropy(&mut self, words: [u32; 6]) -> bool {
        if self.cc310_sampling().is_none() {
            return false;
        }
        let h = &mut self.cc310;
        h.rng.data = Some(words);
        h.rng.status |= 1;
        if h.rng.mask & 1 == 0 {
            h.pending |= 1 << 10
        }
        true
    }
}
