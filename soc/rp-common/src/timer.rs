//! System timer of the RP2040 (§4.6) and RP2350 (§12.8).
//!
//! Register offsets follow the RP2350. The RP2040 lacks LOCKED and SOURCE, so its interrupt
//! registers start 8 bytes lower.
use crate::write_kind::WriteKind;
use mimop::time::Tick;

pub const TIMEHW: u32 = 0x00;
pub const TIMELW: u32 = 0x04;
pub const TIMEHR: u32 = 0x08;
pub const TIMELR: u32 = 0x0c;
pub const ALARM0: u32 = 0x10;
pub const ALARM3: u32 = 0x1c;
pub const ARMED: u32 = 0x20;
pub const TIMERAWH: u32 = 0x24;
pub const TIMERAWL: u32 = 0x28;
pub const DBGPAUSE: u32 = 0x2c;
pub const PAUSE: u32 = 0x30;
pub const LOCKED: u32 = 0x34;
pub const SOURCE: u32 = 0x38;
pub const INTR: u32 = 0x3c;
pub const INTE: u32 = 0x40;
pub const INTF: u32 = 0x44;
pub const INTS: u32 = 0x48;

/// Counts reference ticks, one in `period`, or every tick of `clk_sys`. The tick generator is
/// outside the timer, so `phase` follows it whatever the timer does.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Counter {
    since: u64,
    count: u64,
    phase: u64,
    period: u64,
    clk_sys: bool,
    paused: bool,
}

impl Counter {
    fn elapsed(&self, tick: u64) -> u64 {
        tick.saturating_sub(self.since) + self.phase
    }

    fn now(&self, tick: u64) -> u64 {
        self.count.wrapping_add(if self.paused {
            0
        } else if self.clk_sys {
            tick.saturating_sub(self.since)
        } else {
            self.elapsed(tick) / self.period
        })
    }

    fn rebase(&mut self, tick: u64) {
        self.count = self.now(tick);
        self.phase = self.elapsed(tick) % self.period;
        self.since = tick;
    }

    fn pause(&mut self, tick: u64, paused: bool) {
        if self.paused != paused {
            self.rebase(tick);
            self.paused = paused;
        }
    }

    /// First tick after `tick` at which the count differs.
    fn next_change(&self, tick: u64) -> u64 {
        if self.paused {
            return u64::MAX;
        }
        if self.clk_sys {
            return tick.saturating_add(1);
        }
        tick.saturating_add(self.period - self.elapsed(tick) % self.period)
    }

    /// First tick from `tick` on at which the count reaches `target`.
    fn reaches(&self, tick: u64, target: u64) -> u64 {
        let counts = target.wrapping_sub(self.now(tick));
        if counts == 0 {
            return tick;
        }
        let period = if self.clk_sys { 1 } else { self.period };
        self.next_change(tick)
            .saturating_add((counts - 1).saturating_mul(period))
    }
}

/// `MHZ` is the system clock. `RP2350` adds the LOCKED and SOURCE registers.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Timer<const MHZ: u64, const RP2350: bool> {
    counter: Counter,
    latched_high: u32,
    staged_low: u32,
    alarm: [u32; 4],
    /// Count at which each armed alarm matches. An alarm behind the counter waits for the low
    /// word to come around (§4.6.3).
    due: [u64; 4],
    armed: u8,
    inte: u8,
    intf: u8,
    raw: u8,
    pause: bool,
    dbgpause: u8,
    debug_halted: u8,
    locked: bool,
}

impl<const MHZ: u64, const RP2350: bool> Default for Timer<MHZ, RP2350> {
    fn default() -> Self {
        Self {
            counter: Counter {
                since: 0,
                count: 0,
                phase: 0,
                period: MHZ,
                clk_sys: false,
                paused: false,
            },
            latched_high: 0,
            staged_low: 0,
            alarm: [0; 4],
            due: [0; 4],
            armed: 0,
            inte: 0,
            intf: 0,
            raw: 0,
            pause: false,
            dbgpause: 3,
            debug_halted: 0,
            locked: false,
        }
    }
}

impl<const MHZ: u64, const RP2350: bool> Timer<MHZ, RP2350> {
    pub fn new() -> Self {
        Self::default()
    }

    fn register(offset: u32) -> u32 {
        if RP2350 || offset < LOCKED {
            offset
        } else {
            offset + 8
        }
    }

    pub fn reset_at(&mut self, tick: Tick) {
        let old = std::mem::take(self);
        self.debug_halted = old.debug_halted;
        self.counter.phase = old.counter.elapsed(tick.0) % MHZ;
        self.counter.since = tick.0;
        self.apply_pause(tick.0);
    }

    /// For `ticks` from `start` on, the clock of the timer or of the tick generator stands still.
    pub fn defer(&mut self, start: u64, ticks: u64, clock: bool, reference: bool) {
        let c = &mut self.counter;
        c.rebase(start);
        if !clock && c.clk_sys && !c.paused {
            c.count = c.count.wrapping_add(ticks);
        }
        if !reference {
            c.phase = (c.phase + ticks) % c.period;
        }
        c.since = start + ticks;
    }

    /// `cores` has a bit for each core in debug state.
    pub fn set_debug_halted(&mut self, cores: u8, tick: Tick) {
        self.debug_halted = cores;
        self.apply_pause(tick.0);
    }

    fn apply_pause(&mut self, tick: u64) {
        let paused = self.pause || self.dbgpause & self.debug_halted != 0;
        self.counter.pause(tick, paused);
    }

    /// First tick after `tick` at which the time registers change.
    pub fn next_change(&self, tick: Tick) -> u64 {
        self.counter.next_change(tick.0)
    }

    pub fn latched_high(&self) -> u32 {
        self.latched_high
    }

    /// For the replay of a polling loop on a copy of the latch.
    pub fn set_latched_high(&mut self, value: u32) {
        self.latched_high = value;
    }

    /// Reads one of the time registers. A read of TIMELR latches the high word in `latch`.
    #[inline]
    pub fn time_read(&self, tick: Tick, offset: u32, latch: &mut u32) -> Option<u32> {
        let time = || self.counter.now(tick.0);
        Some(match offset {
            TIMEHR => *latch,
            TIMELR => {
                let time = time();
                *latch = (time >> 32) as u32;
                time as u32
            }
            TIMERAWH => (time() >> 32) as u32,
            TIMERAWL => time() as u32,
            _ => return None,
        })
    }

    /// TIMEHR shows the present high word, because a debugger leaves the latch alone.
    pub fn debug_read(&self, tick: Tick, offset: u32) -> u32 {
        let mut latch = (self.counter.now(tick.0) >> 32) as u32;
        if let Some(value) = self.time_read(tick, offset, &mut latch) {
            return value;
        }
        match Self::register(offset) {
            o @ ALARM0..=ALARM3 if o & 3 == 0 => self.alarm[((o - ALARM0) / 4) as usize],
            ARMED => self.armed.into(),
            DBGPAUSE => u32::from(self.dbgpause) << 1,
            PAUSE => self.pause.into(),
            LOCKED => self.locked.into(),
            SOURCE => self.counter.clk_sys.into(),
            INTR => self.raw.into(),
            INTE => self.inte.into(),
            INTF => self.intf.into(),
            INTS => self.ints().into(),
            _ => 0,
        }
    }

    pub fn read(&mut self, tick: Tick, offset: u32) -> u32 {
        let mut latch = self.latched_high;
        if let Some(value) = self.time_read(tick, offset, &mut latch) {
            self.latched_high = latch;
            return value;
        }
        self.debug_read(tick, offset)
    }

    pub fn ints(&self) -> u8 {
        (self.raw | self.intf) & self.inte
    }

    pub fn write(&mut self, tick: Tick, offset: u32, value: u32) {
        if self.locked {
            return;
        }
        let bits = value as u8 & 0xf;
        match Self::register(offset) {
            TIMELW => self.staged_low = value,
            TIMEHW => {
                self.counter.rebase(tick.0);
                self.counter.count = u64::from(value) << 32 | u64::from(self.staged_low);
                for i in 0..4 {
                    self.aim(i, tick);
                }
            }
            o @ ALARM0..=ALARM3 if o & 3 == 0 => {
                let i = ((o - ALARM0) / 4) as usize;
                self.alarm[i] = value;
                self.armed |= 1 << i;
                self.raw &= !(1 << i);
                self.aim(i, tick);
            }
            ARMED => self.armed &= !bits,
            DBGPAUSE => {
                self.dbgpause = (value >> 1) as u8 & 3;
                self.apply_pause(tick.0);
            }
            PAUSE => {
                self.pause = value & 1 != 0;
                self.apply_pause(tick.0);
            }
            LOCKED => self.locked = value & 1 != 0,
            SOURCE => {
                self.counter.rebase(tick.0);
                self.counter.clk_sys = value & 1 != 0;
            }
            INTR => self.raw &= !bits,
            INTE => self.inte = bits,
            INTF => self.intf = bits,
            _ => {}
        }
    }

    /// Writes through the atomic aliases. INTR and ARMED clear the written bits whatever the
    /// alias, as the SDK does with `hw_clear_bits`.
    pub fn write_kind(&mut self, tick: Tick, offset: u32, value: u32, kind: WriteKind) {
        let clears = matches!(Self::register(offset), INTR | ARMED);
        let value = if kind == WriteKind::Normal || clears {
            value
        } else {
            kind.apply(self.debug_read(tick, offset), value)
        };
        self.write(tick, offset, value);
    }

    fn aim(&mut self, alarm: usize, tick: Tick) {
        let now = self.counter.now(tick.0);
        self.due[alarm] = now.wrapping_add(self.alarm[alarm].wrapping_sub(now as u32).into());
    }

    /// Counts left until an alarm matches, across a wrap of all 64 bits.
    fn until(&self, alarm: usize, now: u64) -> i64 {
        self.due[alarm].wrapping_sub(now) as i64
    }

    /// Fires the alarms that matched and returns those with an enabled interrupt.
    pub fn step(&mut self, tick: Tick) -> u8 {
        let now = self.counter.now(tick.0);
        let mut fired = 0;
        for i in 0..4 {
            if self.armed & (1 << i) != 0 && self.until(i, now) <= 0 {
                fired |= 1 << i;
            }
        }
        self.armed &= !fired;
        self.raw |= fired;
        fired & self.inte
    }

    #[inline]
    pub fn has_armed_alarms(&self) -> bool {
        self.armed != 0
    }

    /// Without this, INTS is zero.
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.inte != 0
    }

    /// Tick at which the next alarm fires.
    pub fn next_due(&self, tick: Tick) -> Option<Tick> {
        if self.armed == 0 {
            return None;
        }
        let now = self.counter.now(tick.0);
        let left = (0..4)
            .filter(|i| self.armed & (1 << i) != 0)
            .map(|i| self.until(i, now))
            .min()?;
        if left <= 0 {
            return Some(tick);
        }
        let due = now.wrapping_add(left as u64);
        (!self.counter.paused).then(|| Tick(self.counter.reaches(tick.0, due)))
    }
}

impl<const MHZ: u64, const RP2350: bool> mimop::state::RestoreState for Timer<MHZ, RP2350> {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.counter.period != MHZ || self.counter.phase >= MHZ || self.armed > 15 {
            return Err(mimop::state::StateError::InvalidState("timer".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests;
