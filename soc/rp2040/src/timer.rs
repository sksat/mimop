use mimop::time::Tick;

/// RP2040 TIMER peripheral (0x40054000).
///
/// 64-bit microsecond counter with 4 alarms.
/// Counter maps to virtual time: 1 tick = 1 sys_clk cycle.
/// At 125 MHz, 125 ticks = 1 us.
///
/// Registers:
/// - TIMEHW/TIMELW (0x00/0x04): Write high/low (TIMELW triggers latch)
/// - TIMEHR/TIMELR (0x08/0x0C): Read high/low (TIMELR latches high)
/// - TIMERAWH/TIMERAWL (0x24/0x28): Raw read (no latch)
/// - ALARM0-3 (0x10-0x1C)
/// - ARMED (0x20)
/// - INTE/INTF/INTS (0x38/0x3C/0x40)
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Timer {
    pub(crate) stopped: u64,
    /// Counter offset: actual_time = virtual_time_us + offset
    offset: i64,
    /// Latched high word from TIMELR read
    latched_high: u32,
    /// Alarm target values (microseconds)
    alarm: [u32; 4],
    /// Armed bitmask (bits 0-3)
    armed: u8,
    /// Interrupt enable
    inte: u8,
    /// Interrupt force
    intf: u8,
    /// Raw interrupt status (set when alarm fires)
    raw_ints: u8,
}

/// RP2040 default system clock (125 MHz), which is also the unit of `Tick`.
///
/// Shared with peripherals that convert wire time to ticks (e.g. the PL011
/// paced RX path).
pub const SYS_CLK_HZ: u64 = 125_000_000;

/// System-clock ticks per microsecond: the granularity of every TIMER time
/// register value.
pub const TICKS_PER_US: u64 = SYS_CLK_HZ / 1_000_000;

impl Timer {
    /// Reset the counter within the current global microsecond cell.
    pub fn reset_at(&mut self, tick: Tick) {
        *self = Self::new();
        self.offset = -((tick.0 / TICKS_PER_US) as i64);
    }
    pub fn new() -> Self {
        Self::default()
    }

    /// Convert a virtual Tick to microseconds.
    fn tick_to_us(tick: Tick) -> u64 {
        tick.0 / TICKS_PER_US
    }

    /// The first tick strictly after `tick` whose microsecond differs, i.e.
    /// the next multiple of [`TICKS_PER_US`]. Saturates instead of wrapping.
    /// Assumes one microsecond per `TICKS_PER_US` ticks without pause. PAUSE
    /// (0x30), DBGPAUSE (0x2C), and the WATCHDOG TICK generator are not
    /// modelled; writes to them are ignored. If any is modelled, this must
    /// take `&self` and `timer_fast_forward` in system.rs must be revisited.
    pub fn next_value_change(tick: Tick) -> u64 {
        (tick.0 / TICKS_PER_US)
            .saturating_add(1)
            .saturating_mul(TICKS_PER_US)
    }

    /// The high word last latched by a TIMELR read.
    pub fn latched_high(&self) -> u32 {
        self.latched_high
    }

    /// Overwrite the TIMELR-latched high word (used when replaying laps on a
    /// clone of the peripheral).
    pub fn set_latched_high(&mut self, value: u32) {
        self.latched_high = value;
    }

    /// Read one of the four time registers without touching `self` except for
    /// `latch`, which the caller owns. This is the single source of the
    /// TIMELR latch semantics shared by [`Self::read`] and the fast-forward
    /// lap simulator:
    ///
    /// - `0x08` TIMEHR: `*latch`
    /// - `0x0C` TIMELR: the low word, then `*latch = high word`
    /// - `0x24` TIMERAWH: the raw high word (no latch)
    /// - `0x28` TIMERAWL: the raw low word (no latch)
    ///
    /// Any other offset returns `None`.
    /// The fast-forward treats these values as a function of the tick under
    /// the unpaused counter assumption documented on [`Self::next_value_change`].
    pub fn time_read(&self, tick: Tick, offset: u32, latch: &mut u32) -> Option<u32> {
        match offset {
            0x08 => Some(*latch),
            0x0C => {
                let us = self.current_us(tick);
                *latch = (us >> 32) as u32;
                Some(us as u32)
            }
            0x24 => Some((self.current_us(tick) >> 32) as u32),
            0x28 => Some(self.current_us(tick) as u32),
            _ => None,
        }
    }

    /// Ticks for which the clock of the timer ran.
    #[inline]
    pub(crate) fn running(&self, tick: Tick) -> Tick {
        Tick(tick.0.wrapping_sub(self.stopped))
    }

    /// Get current time in microseconds, with offset applied.
    fn current_us(&self, tick: Tick) -> u64 {
        (Self::tick_to_us(self.running(tick)) as i64 + self.offset) as u64
    }

    /// Non-destructive debug read. Returns register values without side effects
    /// (TIMELR does not latch TIMEHR; uses TIMERAWL/TIMERAWH semantics instead).
    pub fn debug_read(&self, tick: Tick, offset: u32) -> u32 {
        match offset {
            0x08 => {
                // TIMEHR: return raw high (not the stale latched value)
                (self.current_us(tick) >> 32) as u32
            }
            0x0C => {
                // TIMELR: return raw low without latching high
                self.current_us(tick) as u32
            }
            0x24 => (self.current_us(tick) >> 32) as u32,
            0x28 => self.current_us(tick) as u32,
            0x10..=0x1C if (offset & 3) == 0 => {
                let idx = ((offset - 0x10) / 4) as usize;
                self.alarm[idx]
            }
            0x20 => self.armed as u32,
            0x38 => self.inte as u32,
            0x3C => self.intf as u32,
            0x40 => ((self.raw_ints | self.intf) & self.inte) as u32,
            _ => 0,
        }
    }

    /// Read a timer register. `offset` is relative to TIMER base (0x40054000).
    pub fn read(&mut self, tick: Tick, offset: u32) -> u32 {
        let mut latch = self.latched_high;
        if let Some(value) = self.time_read(tick, offset, &mut latch) {
            self.latched_high = latch;
            return value;
        }
        match offset {
            0x10..=0x1C if (offset & 3) == 0 => {
                let idx = ((offset - 0x10) / 4) as usize;
                self.alarm[idx]
            }
            0x20 => self.armed as u32,
            0x38 => self.inte as u32,
            0x3C => self.intf as u32,
            0x40 => {
                // INTS: (raw_ints | intf) & inte
                ((self.raw_ints | self.intf) & self.inte) as u32
            }
            _ => 0,
        }
    }

    /// Write a timer register.
    pub fn write(&mut self, tick: Tick, offset: u32, value: u32) {
        match offset {
            0x00 => {
                // TIMEHW: write high part of offset
                // The offset is: new_time = (TIMEHW:TIMELW), so offset = new_time - tick_us
                let current_low = self.current_us(tick) as u32;
                let new_time = ((value as u64) << 32) | (current_low as u64);
                self.offset = new_time as i64 - Self::tick_to_us(self.running(tick)) as i64;
            }
            0x04 => {
                // TIMELW: write low part, uses last TIMEHW
                let current_high = (self.current_us(tick) >> 32) as u32;
                let new_time = ((current_high as u64) << 32) | (value as u64);
                self.offset = new_time as i64 - Self::tick_to_us(self.running(tick)) as i64;
            }
            0x10..=0x1C if (offset & 3) == 0 => {
                let idx = ((offset - 0x10) / 4) as usize;
                self.alarm[idx] = value;
                self.armed |= 1 << idx;
                // Clear raw interrupt for this alarm
                self.raw_ints &= !(1 << idx);
            }
            0x20 => {
                // ARMED: writing 1 disarms
                self.armed &= !(value as u8 & 0x0F);
            }
            0x38 => self.inte = value as u8 & 0x0F,
            0x3C => self.intf = value as u8 & 0x0F,
            0x40 => {
                // INTS: write-1-to-clear raw_ints
                // Actually INTR (0x34) is the W1C register
                // INTS is read-only. Let's handle INTR at 0x34.
            }
            0x34 => {
                // INTR: write-1-to-clear
                self.raw_ints &= !(value as u8 & 0x0F);
            }
            _ => {}
        }
    }

    /// Step the timer: check if any armed alarms have fired.
    /// Returns a bitmask of IRQs to set pending (alarm 0-3 map to IRQ 0-3).
    pub fn step(&mut self, tick: Tick) -> u8 {
        let current_low = self.current_us(tick) as u32;
        let mut fired = 0u8;
        for i in 0..4 {
            if self.armed & (1 << i) != 0 {
                // Alarm fires when TIMERAWL matches alarm value
                // Simple comparison (no wrapping logic)
                if current_low >= self.alarm[i] {
                    self.armed &= !(1 << i);
                    self.raw_ints |= 1 << i;
                    if self.inte & (1 << i) != 0 {
                        fired |= 1 << i;
                    }
                }
            }
        }
        fired
    }

    /// Whether any alarm is currently armed.
    #[inline]
    pub fn has_armed_alarms(&self) -> bool {
        self.armed != 0
    }

    /// Returns true if any timer interrupt enable or force bits are set.
    /// When false, INTS is guaranteed to be 0, so the system can skip
    /// timer IRQ settling entirely.
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.inte != 0 || self.intf != 0
    }

    /// Get the next tick when an alarm will fire, if any.
    /// Returns the current tick if an alarm is already due (past or equal).
    pub fn next_due(&self, tick: Tick) -> Option<Tick> {
        // Early exit when no alarms armed — avoids tick_to_us division.
        if self.armed == 0 {
            return None;
        }
        let current_us = self.current_us(tick) as u32;
        let mut earliest_delta: Option<u32> = None;
        for i in 0..4 {
            if self.armed & (1 << i) != 0 {
                let target = self.alarm[i];
                if target <= current_us {
                    return Some(tick);
                }
                let delta = target - current_us;
                match earliest_delta {
                    None => earliest_delta = Some(delta),
                    Some(e) if delta < e => earliest_delta = Some(delta),
                    _ => {}
                }
            }
        }
        earliest_delta.map(|delta_us| {
            let delta_ticks = (delta_us as u64) * (SYS_CLK_HZ / 1_000_000);
            Tick(tick.0 + delta_ticks)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick_at_us(us: u64) -> Tick {
        Tick(us * (SYS_CLK_HZ / 1_000_000))
    }

    #[test]
    fn initial_time_zero() {
        let mut timer = Timer::new();
        let tick = Tick(0);
        assert_eq!(timer.read(tick, 0x0C), 0); // TIMELR
        assert_eq!(timer.read(tick, 0x08), 0); // TIMEHR
    }

    #[test]
    fn time_advances() {
        let mut timer = Timer::new();
        let tick = tick_at_us(1000);
        assert_eq!(timer.read(tick, 0x0C), 1000);
    }

    #[test]
    fn time_latch_read() {
        let mut timer = Timer::new();
        let tick = tick_at_us(0x1_00000042);
        // Read TIMELR first (latches high)
        let low = timer.read(tick, 0x0C);
        let high = timer.read(tick, 0x08);
        assert_eq!(low, 0x00000042);
        assert_eq!(high, 0x00000001);
    }

    #[test]
    fn alarm_fires() {
        let mut timer = Timer::new();
        // Set alarm0 to fire at 100us
        timer.write(Tick(0), 0x10, 100);
        assert_eq!(timer.armed & 1, 1);

        // Enable interrupt
        timer.write(Tick(0), 0x38, 1);

        // At 99us, not yet
        let fired = timer.step(tick_at_us(99));
        assert_eq!(fired, 0);
        assert_eq!(timer.armed & 1, 1);

        // At 100us, fires
        let fired = timer.step(tick_at_us(100));
        assert_eq!(fired, 1);
        assert_eq!(timer.armed & 1, 0); // disarmed
        assert_eq!(timer.raw_ints & 1, 1); // raw interrupt set
    }

    #[test]
    fn alarm_disarm() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x10, 100);
        assert_eq!(timer.armed & 1, 1);
        timer.write(Tick(0), 0x20, 1); // disarm
        assert_eq!(timer.armed & 1, 0);
    }

    #[test]
    fn intr_write_1_to_clear() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x10, 100);
        timer.write(Tick(0), 0x38, 1);
        timer.step(tick_at_us(100));
        assert_eq!(timer.raw_ints & 1, 1);

        // Clear via INTR
        timer.write(Tick(0), 0x34, 1);
        assert_eq!(timer.raw_ints & 1, 0);
    }

    #[test]
    fn next_due_returns_alarm_tick() {
        let mut timer = Timer::new();
        let now = tick_at_us(50);
        timer.write(now, 0x10, 100); // alarm0 at 100us
        let due = timer.next_due(now);
        assert!(due.is_some());
        // Should be at 100us
        let expected = tick_at_us(100);
        assert_eq!(due.unwrap(), expected);
    }

    #[test]
    fn ints_register() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x10, 100);
        timer.write(Tick(0), 0x38, 1); // INTE = 1
        timer.step(tick_at_us(100));

        // INTS = (raw_ints | intf) & inte
        assert_eq!(timer.read(Tick(0), 0x40), 1);
    }

    #[test]
    fn has_armed_alarms_default_false() {
        let timer = Timer::new();
        assert!(!timer.has_armed_alarms());
    }

    #[test]
    fn has_armed_alarms_after_arm() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x10, 100); // arm alarm0
        assert!(timer.has_armed_alarms());
    }

    #[test]
    fn has_armed_alarms_after_fire() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x10, 100);
        assert!(timer.has_armed_alarms());
        timer.step(tick_at_us(100)); // fires and disarms
        assert!(!timer.has_armed_alarms());
    }

    #[test]
    fn has_armed_alarms_after_disarm() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x10, 100);
        timer.write(Tick(0), 0x20, 1); // disarm via ARMED register
        assert!(!timer.has_armed_alarms());
    }

    #[test]
    fn has_irq_enabled_default_false() {
        let timer = Timer::new();
        assert!(!timer.has_irq_enabled());
    }

    #[test]
    fn has_irq_enabled_with_inte() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x38, 0x01); // INTE = alarm0
        assert!(timer.has_irq_enabled());
    }

    #[test]
    fn has_irq_enabled_with_intf() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x3C, 0x02); // INTF = alarm1
        assert!(timer.has_irq_enabled());
    }

    #[test]
    fn has_irq_enabled_cleared_after_disable() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x38, 0x0F); // INTE = all alarms
        assert!(timer.has_irq_enabled());
        timer.write(Tick(0), 0x38, 0x00); // INTE = 0
        assert!(!timer.has_irq_enabled());
    }

    // -----------------------------------------------------------------------
    // Optimization invariant: next_due early exit when no alarms armed
    // -----------------------------------------------------------------------

    #[test]
    fn next_due_none_when_no_alarms_armed() {
        let timer = Timer::new();
        // No alarms armed → next_due must return None (skips tick_to_us division)
        assert_eq!(timer.next_due(Tick(0)), None);
        assert_eq!(timer.next_due(Tick(1_000_000)), None);
    }

    #[test]
    fn next_due_returns_none_after_alarm_fires() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x10, 100); // arm alarm0 at 100us
        assert!(timer.next_due(Tick(0)).is_some());
        timer.step(tick_at_us(100)); // fires and disarms
        assert_eq!(
            timer.next_due(tick_at_us(200)),
            None,
            "next_due must return None after last alarm fires"
        );
    }

    #[test]
    fn next_due_returns_none_after_manual_disarm() {
        let mut timer = Timer::new();
        timer.write(Tick(0), 0x10, 100); // arm alarm0
        timer.write(Tick(0), 0x14, 200); // arm alarm1
        assert!(timer.next_due(Tick(0)).is_some());
        timer.write(Tick(0), 0x20, 0x03); // disarm both via ARMED register
        assert_eq!(
            timer.next_due(Tick(0)),
            None,
            "next_due must return None after manual disarm"
        );
    }

    #[test]
    fn time_read_agrees_with_read_for_all_four_offsets() {
        let tick = tick_at_us(0x1_0000_0042);
        let later = tick_at_us(0x2_0000_0007);
        let mut timer = Timer::new();
        let mut latch = 0;
        for (at, offset, expected, expected_latch) in [
            (tick, 0x28, 0x42, 0),
            (tick, 0x24, 1, 0),
            (tick, 0x08, 0, 0),
            (tick, 0x0C, 0x42, 1),
            (tick, 0x08, 1, 1),
            (later, 0x24, 2, 1),
            (later, 0x08, 1, 1),
            (later, 0x0C, 7, 2),
            (later, 0x08, 2, 2),
        ] {
            assert_eq!(timer.time_read(at, offset, &mut latch), Some(expected));
            assert_eq!(latch, expected_latch);
            assert_eq!(timer.read(at, offset), expected, "offset {offset:#x}");
            assert_eq!(timer.latched_high(), expected_latch);
        }
        for offset in [0x00, 0x04, 0x10, 0x20, 0x40, 0x2C] {
            assert_eq!(timer.time_read(tick, offset, &mut 0), None);
        }
    }

    #[test]
    fn next_value_change_rounds_up_to_the_next_microsecond() {
        assert_eq!(Timer::next_value_change(Tick(0)), TICKS_PER_US);
        assert_eq!(Timer::next_value_change(Tick(124)), TICKS_PER_US);
        assert_eq!(Timer::next_value_change(Tick(125)), 2 * TICKS_PER_US);
        assert_eq!(Timer::next_value_change(Tick(249)), 2 * TICKS_PER_US);
    }
}
