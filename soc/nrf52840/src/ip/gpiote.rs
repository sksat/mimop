use super::*;
const TASKS_OUT: u32 = 0;
const TASKS_SET: u32 = 0x30;
const TASKS_CLR: u32 = 0x60;
const CONFIG: u32 = 0x510;
const EVENTS_IN: u32 = 0x100;
const EVENTS_PORT: u32 = 0x17c;
const MODE: u32 = 3;
const LO_TO_HI: u32 = 1;
const HI_TO_LO: u32 = 2;
const TOGGLE: u32 = 3;
const EVENT: u32 = 1;
const TASK: u32 = 3;
const OUTINIT: u32 = 1 << 20;
fn pin(c: u32) -> u64 {
    1 << ((c >> 8) & 63)
}
fn polarity(c: u32) -> u32 {
    (c >> 16) & 3
}
#[derive(Default, Serialize, Deserialize)]
pub struct Gpiote {
    config: [u32; 8],
    high: u8,
    pub events: Events,
}
impl Gpiote {
    /// Pins of the channels in event or task mode.
    pub fn pins(&self) -> u64 {
        self.config
            .iter()
            .filter(|&&c| c & MODE != 0)
            .fold(0, |mask, &c| mask | pin(c))
    }
    pub fn is_task(o: u32) -> bool {
        [TASKS_OUT, TASKS_SET, TASKS_CLR]
            .iter()
            .any(|&b| index(o, b, 8).is_some())
    }
    pub fn outputs(&self) -> (u64, u64) {
        let (mut mask, mut level) = (0, 0);
        for (i, &c) in self.config.iter().enumerate() {
            if c & MODE == TASK {
                mask |= pin(c);
                if self.high & (1 << i) != 0 {
                    level |= pin(c)
                }
            }
        }
        (mask, level)
    }
    pub fn edges(&mut self, old: u64, new: u64, port: bool) -> u32 {
        let mut flags = u32::from(port) << 31;
        for (i, &c) in self.config.iter().enumerate() {
            if c & MODE == EVENT && (old ^ new) & pin(c) != 0 {
                let edge = if new & pin(c) != 0 {
                    LO_TO_HI
                } else {
                    HI_TO_LO
                };
                if polarity(c) & edge != 0 {
                    flags |= 1 << i
                }
            }
        }
        self.events.flags |= flags;
        flags
    }
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        if let Some(i) = index(o, CONFIG, 8) {
            if let Some(c) = w {
                if c & MODE == 2
                    || (c & MODE != 0
                        && (pin(c) >= 1 << 48
                            || self.config.iter().enumerate().any(|(j, &other)| {
                                j != i && other & MODE != 0 && pin(c) == pin(other)
                            })))
                {
                    return None;
                }
                self.config[i] = c;
                if c & OUTINIT != 0 {
                    self.high |= 1 << i
                } else {
                    self.high &= !(1 << i)
                }
            }
            return Some(self.config[i]);
        }
        for (base, op) in [(TASKS_OUT, 0), (TASKS_SET, 1), (TASKS_CLR, 2)] {
            if let Some(i) = index(o, base, 8) {
                let c = self.config[i];
                if w == Some(1) && c & MODE == TASK {
                    match if op == 0 { polarity(c) } else { op } {
                        LO_TO_HI => self.high |= 1 << i,
                        HI_TO_LO => self.high &= !(1 << i),
                        TOGGLE => self.high ^= 1 << i,
                        _ => {}
                    }
                }
                return Some(0);
            }
        }
        let bit = if o == EVENTS_PORT {
            Some(31)
        } else {
            index(o, EVENTS_IN, 8).map(|i| i as u32)
        };
        self.events.access(o, bit, w)
    }
}
