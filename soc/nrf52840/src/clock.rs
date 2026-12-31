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
    pub vbus: u32,
    pub ready: Option<u64>,
    pub due: [Option<u64>; 2],
    pub active: [bool; 2],
    source: u32,
    copy: u32,
    dcdc: [u32; 2],
    disable: u32,
}
impl Clock {
    pub fn advance(&mut self, now: u64) -> u32 {
        let mut flags = 0;
        for i in 0..2 {
            if self.due[i].is_some_and(|t| t <= now) {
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
                        self.due[i] = Some(now.saturating_add(1));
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
            0x11c | 0x120 | 0x124 => return self.events.access(o, Some((o - 0x100) / 4), w),
            HFCLKRUN | LFCLKRUN => {
                let i = usize::from(o == LFCLKRUN);
                return Some((self.active[i] || self.due[i].is_some()).into());
            }
            HFCLKSTAT => return Some(STATE | u32::from(self.active[0])),
            LFCLKSTAT => return Some((self.copy & 3) | if self.active[1] { STATE } else { 0 }),
            LFCLKSRCCOPY => return Some(self.copy),
            LFCLKSRC => &mut self.source,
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
