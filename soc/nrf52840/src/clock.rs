use crate::ip::{Events, index};
use serde::{Deserialize, Serialize};
const HFCLKSTART: u32 = 0;
const HFCLKSTOP: u32 = 4;
const LFCLKSTART: u32 = 8;
const LFCLKSTOP: u32 = 12;
const HFCLKRUN: u32 = 0x408;
const HFCLKSTAT: u32 = 0x40c;
const LFCLKRUN: u32 = 0x414;
const LFCLKSTAT: u32 = 0x418;
const LFCLKSRCCOPY: u32 = 0x41c;
const LFCLKSRC: u32 = 0x518;
const STATE: u32 = 1 << 16;
const DCDCEN: u32 = 0x578;
const DCDCEN0: u32 = 0x580;
const APPROTECT_DISABLE: u32 = 0x558;
#[derive(Default, Serialize, Deserialize)]
pub struct Clock {
    pub events: Events,
    pub trace: u32,
    pub vbus: u32,
    pub ready: Option<u64>,
    pub due: [Option<u64>; 2],
    pub active: [bool; 2],
    debounce: Option<u8>,
    source: u32,
    copy: u32,
    pub dcdc: [u32; 2],
    disable: u32,
}
impl Clock {
    pub fn retained_source(&self) -> u32 {
        self.source
    }
    pub fn restore_source(&mut self, v: u32) {
        self.source = v
    }
    pub fn advance(&mut self, now: u64) -> u32 {
        let mut flags = 0;
        for i in 0..2 {
            if self.due[i].is_some_and(|t| t <= now) {
                if i == 1 && self.copy & 3 == 1 && !self.active[1] {
                    self.active[1] = true;
                    self.due[1] = Some(now.saturating_add(249000 * 64));
                    continue;
                }
                self.due[i] = None;
                self.active[i] = true;
                flags |= 1 << i;
            }
        }
        self.events.flags |= flags;
        flags
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        let reg = match o {
            HFCLKSTART | HFCLKSTOP | LFCLKSTART | LFCLKSTOP => {
                if w == Some(1) {
                    let i = (o / 8) as usize;
                    if o & 4 == 0 {
                        if self.active[i] || self.due[i].is_some() {
                            return Some(0);
                        }
                        let delay = if i == 0 {
                            (50 + 16 * u64::from(self.debounce.unwrap_or(16))) * 64
                        } else {
                            match self.source & 3 {
                                0 | 1 => 64000,
                                2 => 1,
                                _ => return None,
                            }
                        };
                        self.due[i] = Some(now.saturating_add(delay));
                        if i == 1 {
                            self.copy = self.source
                        }
                    } else {
                        self.due[i] = None;
                        self.active[i] = false
                    }
                }
                return Some(0);
            }
            0x438 if w.is_none() => return Some(self.vbus),
            0x108 | 0x11c | 0x120 | 0x124 => {
                return self.events.access(o, Some((o - 0x100) / 4), w);
            }
            HFCLKRUN | LFCLKRUN => {
                let i = usize::from(o == LFCLKRUN);
                return Some((self.active[i] || self.due[i].is_some()).into());
            }
            HFCLKSTAT => return Some(STATE | u32::from(self.active[0])),
            LFCLKSTAT => {
                return Some(
                    (if self.due[1].is_some() {
                        0
                    } else {
                        self.copy & 3
                    }) | if self.active[1] { STATE } else { 0 },
                );
            }
            LFCLKSRCCOPY => return Some(self.copy),
            0x528 => {
                if let Some(v) = w {
                    if self.due[0].is_some() || v as u8 == 0 {
                        return None;
                    }
                    self.debounce = Some(v as u8);
                }
                return Some(self.debounce.unwrap_or(16).into());
            }
            LFCLKSRC => &mut self.source,
            0x55c if w.is_none_or(|v| v & !0x30003 == 0 && v >> 16 < 3) => &mut self.trace,
            DCDCEN | DCDCEN0 if w.is_some_and(|v| v > 1) => return None,
            DCDCEN => &mut self.dcdc[0],
            DCDCEN0 => &mut self.dcdc[1],
            APPROTECT_DISABLE => &mut self.disable,
            _ => {
                return self
                    .events
                    .access(o, index(o, 0x100, 2).map(|i| i as u32), w);
            }
        };
        if let Some(v) = w {
            *reg = v
        }
        Some(*reg)
    }
}
