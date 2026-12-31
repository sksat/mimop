use super::*;
#[derive(Serialize, Deserialize)]
pub(super) struct Rng {
    pub signal: Signal,
    state: u32,
    value: u32,
    config: u32,
    shorts: u32,
}
impl Default for Rng {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            state: 0x52840,
            value: 0,
            config: 0,
            shorts: 0,
        }
    }
}
impl Rng {
    pub fn valid(&self) -> bool {
        self.signal.valid(1)
            && self.state != 0
            && self.value <= 255
            && self.shorts <= 1
            && self.config <= 1
    }
    fn start(&mut self, now: u64) {
        self.signal.due =
            Some(now.saturating_add(if self.config == 0 { 64 * 30 } else { 64 * 120 }));
    }
    pub fn advance(&mut self, now: u64) {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        self.value = self.state & 255;
        self.signal.raise(1);
        if self.shorts == 1 {
            self.signal.due = None
        } else {
            self.start(now)
        }
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0 if w == Some(1) => {
                self.start(now.saturating_add(128 * 64));
                Some(0)
            }
            4 if w == Some(1) => {
                self.signal.due = None;
                Some(0)
            }
            0x200 => register(&mut self.shorts, w, 1),
            0x504 => register(&mut self.config, w, 1),
            0x508 if w.is_none() => Some(self.value),
            _ => None,
        }
    }
}
