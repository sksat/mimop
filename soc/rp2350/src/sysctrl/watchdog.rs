//! RP2350 WATCHDOG register block, with the cached deadline used by the scheduler.
//!
//! The watchdog counter decrements on the TICKS watchdog generator grid, so
//! reads and writes rebase the remaining count against the current tick.

use essiun_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x400d_8000;
const WATCHDOG_MASK: u32 = 0x00ff_ffff;
const TICKS_PER_US: u64 = 150;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watchdog {
    ctrl: u32,
    remaining: u32,
    set_at: u64,
    tick_running: bool,
    scratch: [u32; 8],
    triggered: bool,
    deadline: u64,
}

impl Default for Watchdog {
    fn default() -> Self {
        Self {
            ctrl: 0x0700_0000,
            remaining: 0,
            set_at: 0,
            tick_running: false,
            scratch: [0; 8],
            triggered: false,
            deadline: u64::MAX,
        }
    }
}

impl Watchdog {
    fn time(&self, now: u64) -> u32 {
        if self.ctrl & (1 << 30) == 0 || !self.tick_running {
            self.remaining
        } else {
            let elapsed =
                (now.saturating_sub(self.set_at) / TICKS_PER_US).min(u64::from(u32::MAX)) as u32;
            self.remaining.saturating_sub(elapsed)
        }
    }

    fn refresh_deadline(&mut self) {
        self.deadline = if self.triggered {
            self.set_at
        } else if self.ctrl & (1 << 30) != 0 && self.tick_running {
            self.set_at
                .saturating_add(u64::from(self.remaining) * TICKS_PER_US)
        } else {
            u64::MAX
        };
    }

    #[inline]
    pub fn watchdog_deadline(&self) -> u64 {
        self.deadline
    }

    pub fn set_watchdog_tick_running(&mut self, running: bool, now: u64) {
        self.remaining = self.time(now);
        self.set_at = now;
        self.tick_running = running;
        self.refresh_deadline();
    }

    pub fn read(&self, off: u32, now: u64) -> u32 {
        match off {
            0 => self.ctrl | self.time(now),
            8 => 0,
            0xc..=0x28 => self.scratch[((off - 0xc) / 4) as usize],
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind, now: u64) {
        match off {
            0 => {
                let time = self.time(now);
                let old = self.ctrl;
                let next = kind.apply(old, val);
                self.ctrl = next & 0x4700_0000;
                self.remaining = time;
                self.set_at = now;
                self.triggered |= next & (1 << 31) != 0;
                self.refresh_deadline();
            }
            4 => {
                self.remaining = val & WATCHDOG_MASK;
                self.set_at = now;
                self.refresh_deadline();
            }
            0xc..=0x28 => {
                let r = &mut self.scratch[((off - 0xc) / 4) as usize];
                *r = kind.apply(*r, val);
            }
            _ => {}
        }
    }
}
