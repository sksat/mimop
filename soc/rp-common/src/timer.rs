//! System timer of the RP2040 (§4.6) and RP2350 (§12.8).
//!
//! Register offsets follow the RP2350. The RP2040 lacks LOCKED and SOURCE, so its interrupt
//! registers start 8 bytes lower.
use crate::write_kind::WriteKind;
use mimop::{derived_clock::DerivedClock, time::Tick};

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

/// Counts the edges of `reference`, or every tick of `clk_sys`. The tick generator is outside
/// the timer and keeps its phase whatever the timer does.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Counter {
    reference: DerivedClock,
    /// Difference to the running source, or the whole count while paused.
    offset: u64,
    clk_sys: bool,
    paused: bool,
}

impl Counter {
    #[inline]
    fn source(&self, tick: u64) -> u64 {
        if self.clk_sys {
            tick
        } else {
            self.reference.at(tick)
        }
    }

    #[inline]
    fn now(&self, tick: u64) -> u64 {
        if self.paused {
            self.offset
        } else {
            self.offset.wrapping_add(self.source(tick))
        }
    }

    fn set(&mut self, tick: u64, count: u64) {
        self.offset = if self.paused {
            count
        } else {
            count.wrapping_sub(self.source(tick))
        };
    }

    /// Changes the source and keeps the count.
    fn change(&mut self, tick: u64, change: impl FnOnce(&mut Self)) {
        let count = self.now(tick);
        change(self);
        self.set(tick, count);
    }

    fn span(&self, tick: u64) -> TimeSpan {
        let (count, until) = if self.paused {
            (0, u64::MAX)
        } else if self.clk_sys {
            (tick, tick.saturating_add(1))
        } else {
            self.reference.period(tick)
        };
        TimeSpan {
            from: tick,
            until,
            time: self.offset.wrapping_add(count),
        }
    }

    /// First tick from `tick` on at which the count reaches `target`.
    fn reaches(&self, tick: u64, target: u64) -> u64 {
        let counts = target.wrapping_sub(self.now(tick));
        if counts == 0 || self.clk_sys {
            tick.saturating_add(counts)
        } else {
            self.reference
                .tick_of(self.reference.at(tick).saturating_add(counts))
        }
    }
}

/// Ticks in which the counter keeps one value.
#[derive(Clone, Copy, Default)]
pub struct TimeSpan {
    from: u64,
    until: u64,
    time: u64,
}

impl TimeSpan {
    #[inline]
    pub fn contains(&self, tick: u64) -> bool {
        (self.from..self.until).contains(&tick)
    }

    /// First tick at which the counter has another value.
    pub fn until(&self) -> u64 {
        self.until
    }

    /// Reads one of the time registers. A read of TIMELR latches the high word in `latch`.
    #[inline]
    pub fn read(&self, offset: u32, latch: &mut u32) -> Option<u32> {
        time_register(offset, latch, || self.time)
    }
}

#[inline]
fn time_register(offset: u32, latch: &mut u32, time: impl FnOnce() -> u64) -> Option<u32> {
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

/// `MHZ` ticks make a microsecond until the SoC supplies a tick generator. `RP2350` adds the LOCKED and SOURCE registers.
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
                reference: DerivedClock::new(MHZ, 1),
                offset: 0,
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
        self.counter.reference = old.counter.reference;
        self.counter.set(tick.0, 0);
        self.apply_pause(tick.0);
    }

    /// For `ticks` from `start` on, the clock of the timer or of the tick generator stands still.
    pub fn defer(&mut self, start: u64, ticks: u64, clock: bool, reference: bool) {
        let count = self.counter.now(start);
        if reference {
            self.counter.reference.defer(start, ticks);
        }
        let end = start + ticks;
        self.counter.set(start, count);
        if clock {
            self.counter.set(end, count);
        }
    }

    /// The tick generator changes its frequency or phase at `tick`.
    pub fn set_reference(&mut self, tick: Tick, reference: &DerivedClock) {
        self.counter
            .change(tick.0, |c| c.reference = reference.clone());
    }

    /// `cores` has a bit for each core in debug state.
    pub fn set_debug_halted(&mut self, cores: u8, tick: Tick) {
        self.debug_halted = cores;
        self.apply_pause(tick.0);
    }

    fn apply_pause(&mut self, tick: u64) {
        let paused = self.pause || self.dbgpause & self.debug_halted != 0;
        if self.counter.paused != paused {
            self.counter.change(tick, |c| c.paused = paused);
        }
    }

    /// The span of ticks that starts at `tick`.
    pub fn span(&self, tick: Tick) -> TimeSpan {
        self.counter.span(tick.0)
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
        time_register(offset, latch, || self.counter.now(tick.0))
    }

    /// Reads one of the time registers and gives the first tick at which it may change.
    pub fn read_until(&mut self, tick: Tick, offset: u32) -> Option<(u32, u64)> {
        let span = self.span(tick);
        let value = span.read(offset, &mut self.latched_high)?;
        Some((value, span.until))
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
                let time = u64::from(value) << 32 | u64::from(self.staged_low);
                self.counter.set(tick.0, time);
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
                self.counter.change(tick.0, |c| c.clk_sys = value & 1 != 0);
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
    #[inline]
    pub fn next_due(&self, tick: Tick) -> Option<Tick> {
        if self.armed == 0 {
            return None;
        }
        self.next_alarm(tick)
    }

    fn next_alarm(&self, tick: Tick) -> Option<Tick> {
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
        if !self.counter.reference.valid() || self.armed > 15 {
            return Err(mimop::state::StateError::InvalidState("timer".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests;
