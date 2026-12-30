//! RP2040 RTC (real-time clock) peripheral (0x4005_c000).
//!
//! Calendar real-time clock with one programmable alarm. On real hardware the
//! block runs from a divided `clk_rtc` (nominally 46.875 kHz on RP2040,
//! datasheet §4.8): `CLKDIV_M1 + 1` ticks of the RTC reference clock advance
//! the SEC counter by one. The clock generator supplies the source and 24.8 divider.
//!
//! This is an RP-custom peripheral (DESIGN.md §17): the register model is
//! specific to RP2040 (RP2350 replaces the block entirely), so it lives in
//! the RP2040 SoC crate rather than `rp-common`. The structure follows
//! the `timer.rs` / `adc.rs` flavour — a pure model advanced by virtual time,
//! with `step` / `next_due` driven by `system.rs`.
//!
//! Registers (offset from base):
//! - CLKDIV_M1   (0x00): clock divider minus 1 (16-bit)
//! - SETUP_0     (0x04): `year[23:12]` / `month[11:8]` / `day[4:0]`
//! - SETUP_1     (0x08): `dotw[26:24]` / `hour[20:16]` / `min[13:8]` / `sec[5:0]`
//! - CTRL        (0x0C): LOAD(4, WO), RTC_ENABLE(0, RW), RTC_ACTIVE(1, RO)
//! - IRQ_SETUP_0 (0x10): MATCH_ACTIVE(29, RO), MATCH_ENA(28), YEAR_ENA(26), MONTH_ENA(25),
//!   DAY_ENA(24), `year[23:12]`, `month[11:8]`, `day[4:0]`
//! - IRQ_SETUP_1 (0x14): DOTW_ENA(31), HOUR_ENA(30), MIN_ENA(29), SEC_ENA(28),
//!   `dotw[26:24]`, `hour[20:16]`, `min[13:8]`, `sec[5:0]`
//! - RTC_1       (0x18, RO): current year/month/day
//! - RTC_0       (0x1C, RO): current dotw/hour/min/sec
//! - INTR        (0x20, RO): raw interrupt status
//! - INTE        (0x24): interrupt enable
//! - INTF        (0x28): interrupt force
//! - INTS        (0x2C, RO): interrupt status after mask
//!
//! Known limitations:
//! - DOTW (day of the week) does not auto-advance with the calendar. The
//!   datasheet specifies the field is user-maintained (no on-chip rollover),
//!   so the model preserves DOTW across SEC rollovers and only updates it via
//!   SETUP_1 + CTRL.LOAD or an alarm match.

use mimop::time::Tick;

/// RTC base address on RP2040.
pub const RTC_BASE: u32 = 0x4005_c000;
/// Size of the RTC register block (4 KB APB slot).
pub const RTC_SIZE: u32 = 0x1000;

// CTRL bits.
const CTRL_RTC_ENABLE: u32 = 1 << 0;
const CTRL_RTC_ACTIVE: u32 = 1 << 1;
const CTRL_LOAD: u32 = 1 << 4;

// IRQ_SETUP_0 enable bits.
const IRQ0_DAY_ENA: u32 = 1 << 24;
const IRQ0_MONTH_ENA: u32 = 1 << 25;
const IRQ0_YEAR_ENA: u32 = 1 << 26;
const IRQ0_MATCH_ACTIVE: u32 = 1 << 29;
const MATCH_ENABLE: u32 = 1 << 28;

// IRQ_SETUP_1 enable bits.
const IRQ1_SEC_ENA: u32 = 1 << 28;
const IRQ1_MIN_ENA: u32 = 1 << 29;
const IRQ1_HOUR_ENA: u32 = 1 << 30;
const IRQ1_DOTW_ENA: u32 = 1 << 31;

/// Single interrupt source: alarm match (`INT.RTC`).
const INT_RTC: u32 = 1 << 0;

/// Calendar fields packed together for cheap copy / compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
struct DateTime {
    year: u16,  // 0..=4095
    month: u8,  // 1..=12
    day: u8,    // 1..=31
    dotw: u8,   // 0..=6 (0 = Sunday)
    hour: u8,   // 0..=23
    minute: u8, // 0..=59
    second: u8, // 0..=59
}

impl DateTime {
    /// Pack as SETUP_0 / RTC_1 format: year[23:12] | month[11:8] | day[4:0].
    fn to_setup0(self) -> u32 {
        ((self.year as u32 & 0xFFF) << 12)
            | ((self.month as u32 & 0xF) << 8)
            | (self.day as u32 & 0x1F)
    }

    /// Pack as SETUP_1 / RTC_0 format:
    /// dotw[26:24] | hour[20:16] | min[13:8] | sec[5:0].
    fn to_setup1(self) -> u32 {
        ((self.dotw as u32 & 0x7) << 24)
            | ((self.hour as u32 & 0x1F) << 16)
            | ((self.minute as u32 & 0x3F) << 8)
            | (self.second as u32 & 0x3F)
    }

    /// Decode a SETUP_0 value into year/month/day fields.
    fn apply_setup0(&mut self, value: u32) {
        self.year = ((value >> 12) & 0xFFF) as u16;
        self.month = ((value >> 8) & 0xF) as u8;
        self.day = (value & 0x1F) as u8;
    }

    /// Decode a SETUP_1 value into dotw/hour/min/sec fields.
    fn apply_setup1(&mut self, value: u32) {
        self.dotw = ((value >> 24) & 0x7) as u8;
        self.hour = ((value >> 16) & 0x1F) as u8;
        self.minute = ((value >> 8) & 0x3F) as u8;
        self.second = (value & 0x3F) as u8;
    }
}

/// Whether `(year, month)` is a Gregorian leap February (used for DAY rollover).
fn is_leap_year(year: u16) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

/// Days in month for the given (1-based) month and year.
fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 31, // defensive: invalid month → treat as 31-day to keep advancing
    }
}

/// RP2040 RTC model.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Rtc {
    source: u64,
    divider: u32,
    clkdiv_m1: u16,

    /// SETUP_0/SETUP_1 staging — values written here are latched into the
    /// running calendar only when CTRL.LOAD is written with the RTC disabled.
    setup_pending: DateTime,
    /// SETUP_0 raw value for read-back.
    setup0_raw: u32,
    /// SETUP_1 raw value for read-back.
    setup1_raw: u32,

    /// Running calendar state (visible via RTC_0 / RTC_1).
    now: DateTime,

    /// RTC_ENABLE (CTRL bit 0).
    enabled: bool,
    /// RTC_ACTIVE (CTRL bit 1, RO): set one tick after enable, cleared on
    /// disable. For the simplified model this tracks `enabled` directly —
    /// real hardware has a synchroniser delay we don't model.
    active: bool,

    /// IRQ_SETUP_0/1 raw values.
    irq_setup0: u32,
    irq_setup1: u32,
    /// Remember the comparison level to latch a single interrupt per match.
    match_active: bool,

    /// Number of system ticks accumulated towards the next second.
    /// Reset to 0 on enable and on every second rollover.
    tick_accum: u64,
    /// `Tick` at which `tick_accum` was last advanced. Lets `step()` catch up
    /// after large gaps and lets `next_due` compute the next second's tick.
    last_step_tick: Tick,

    /// Raw interrupt status (set on alarm match, cleared by SW writing INTR).
    raw_ints: u32,
    /// Interrupt enable.
    inte: u32,
    /// Interrupt force.
    intf: u32,
}

impl Default for Rtc {
    fn default() -> Self {
        Self::new()
    }
}

impl Rtc {
    pub(crate) fn set_clock(&mut self, now: Tick, start: Tick, hz: u64, divider: u32) {
        if (self.source, self.divider) == (hz, divider) {
            if self.last_step_tick > now || start > now {
                self.last_step_tick = start;
            }
            return;
        }
        if self.enabled && self.source != 0 {
            self.step(now);
        }
        let old = self.ticks_per_second();
        if hz != 0 {
            self.source = hz;
            self.divider = divider;
            self.tick_accum = (u128::from(self.tick_accum) * u128::from(self.ticks_per_second())
                / u128::from(old)) as u64;
        } else {
            self.source = 0;
            self.tick_accum = 0;
        }
        self.last_step_tick = start;
    }
    pub(crate) fn defer(&mut self, now: u64, ticks: u64) {
        // A gate overlapping crystal startup only delays the running portion.
        let startup = self.last_step_tick.0.saturating_sub(now);
        self.last_step_tick.0 = self
            .last_step_tick
            .0
            .saturating_add(ticks.saturating_sub(startup));
    }
    /// Reset at the current absolute tick so later enable starts from this epoch.
    pub fn reset_at(&mut self, now: Tick) {
        *self = Self {
            source: self.source,
            divider: self.divider,
            ..Self::new()
        };
        self.last_step_tick = now;
    }
    pub fn new() -> Self {
        Self {
            clkdiv_m1: 0,
            source: crate::timer::SYS_CLK_HZ,
            divider: 256,
            setup_pending: DateTime::default(),
            setup0_raw: 0,
            setup1_raw: 0,
            now: DateTime::default(),
            enabled: false,
            active: false,
            irq_setup0: 0,
            irq_setup1: 0,
            match_active: false,
            tick_accum: 0,
            last_step_tick: Tick::ZERO,
            raw_ints: 0,
            inte: 0,
            intf: 0,
        }
    }

    // -----------------------------------------------------------------------
    // Pacing helpers
    // -----------------------------------------------------------------------

    /// Round the entire second once to avoid accumulating per-cycle error.
    #[inline]
    fn ticks_per_second(&self) -> u64 {
        let numerator = u128::from(crate::timer::SYS_CLK_HZ)
            * u128::from(self.divider)
            * (u128::from(self.clkdiv_m1) + 1);
        numerator
            .div_ceil(u128::from(self.source.max(1)) * 256)
            .clamp(1, u128::from(u64::MAX)) as u64
    }

    // -----------------------------------------------------------------------
    // Calendar advancement
    // -----------------------------------------------------------------------

    /// Advance the running calendar by exactly one second.
    /// DOTW is intentionally NOT touched (datasheet: user-maintained).
    fn tick_one_second(&mut self) {
        self.now.second = self.now.second.wrapping_add(1);
        if self.now.second >= 60 {
            self.now.second = 0;
            self.now.minute = self.now.minute.wrapping_add(1);
            if self.now.minute >= 60 {
                self.now.minute = 0;
                self.now.hour = self.now.hour.wrapping_add(1);
                if self.now.hour >= 24 {
                    self.now.hour = 0;
                    self.advance_day();
                }
            }
        }
    }

    /// Advance the running calendar by one day, with month + year rollover.
    /// Month/day are 1-based; year wraps at 4096 (12-bit field).
    fn advance_day(&mut self) {
        // Clamp invalid state defensively so we always make progress.
        if self.now.month == 0 || self.now.month > 12 {
            self.now.month = 1;
        }
        if self.now.day == 0 {
            self.now.day = 1;
        }

        let dim = days_in_month(self.now.year, self.now.month);
        self.now.day = self.now.day.wrapping_add(1);
        if self.now.day > dim {
            self.now.day = 1;
            self.now.month = self.now.month.wrapping_add(1);
            if self.now.month > 12 {
                self.now.month = 1;
                self.now.year = (self.now.year + 1) & 0xFFF;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Alarm match
    // -----------------------------------------------------------------------

    fn alarm_enabled(&self) -> bool {
        if self.irq_setup0 & MATCH_ENABLE == 0 {
            return false;
        }
        self.irq_setup0 & (IRQ0_YEAR_ENA | IRQ0_MONTH_ENA | IRQ0_DAY_ENA) != 0
            || self.irq_setup1 & (IRQ1_DOTW_ENA | IRQ1_HOUR_ENA | IRQ1_MIN_ENA | IRQ1_SEC_ENA) != 0
    }

    /// Real hardware with every field disabled would match each second. This
    /// model treats that as "no alarm", as the SDK does.
    fn check_alarm_match(&self) -> bool {
        if !self.alarm_enabled() {
            return false;
        }

        if self.irq_setup0 & IRQ0_YEAR_ENA != 0 {
            let year = ((self.irq_setup0 >> 12) & 0xFFF) as u16;
            if year != self.now.year {
                return false;
            }
        }
        if self.irq_setup0 & IRQ0_MONTH_ENA != 0 {
            let month = ((self.irq_setup0 >> 8) & 0xF) as u8;
            if month != self.now.month {
                return false;
            }
        }
        if self.irq_setup0 & IRQ0_DAY_ENA != 0 {
            let day = (self.irq_setup0 & 0x1F) as u8;
            if day != self.now.day {
                return false;
            }
        }
        if self.irq_setup1 & IRQ1_DOTW_ENA != 0 {
            let dotw = ((self.irq_setup1 >> 24) & 0x7) as u8;
            if dotw != self.now.dotw {
                return false;
            }
        }
        if self.irq_setup1 & IRQ1_HOUR_ENA != 0 {
            let hour = ((self.irq_setup1 >> 16) & 0x1F) as u8;
            if hour != self.now.hour {
                return false;
            }
        }
        if self.irq_setup1 & IRQ1_MIN_ENA != 0 {
            let min = ((self.irq_setup1 >> 8) & 0x3F) as u8;
            if min != self.now.minute {
                return false;
            }
        }
        if self.irq_setup1 & IRQ1_SEC_ENA != 0 {
            let sec = (self.irq_setup1 & 0x3F) as u8;
            if sec != self.now.second {
                return false;
            }
        }
        true
    }

    /// Evaluate the alarm match; on a 0→1 edge, latch `INTR.RTC`.
    /// Returns the updated match state.
    fn update_alarm(&mut self) -> bool {
        let new_match = self.check_alarm_match();
        if new_match && !self.match_active {
            self.raw_ints |= INT_RTC;
        }
        self.match_active = new_match;
        new_match
    }

    // -----------------------------------------------------------------------
    // Step / scheduling
    // -----------------------------------------------------------------------

    /// Advance the RTC to `tick`. Returns the masked IRQ bitmask
    /// (bit 0 = RTC alarm) — used by `system.rs` IRQ settling.
    pub fn step(&mut self, tick: Tick) -> u32 {
        if !self.enabled || self.source == 0 {
            self.last_step_tick = tick;
            return self.masked_irq();
        }

        let delta = tick.0.saturating_sub(self.last_step_tick.0);
        self.last_step_tick = tick;
        let mut budget = self.tick_accum + delta;
        let period = self.ticks_per_second();
        while budget >= period {
            budget -= period;
            self.tick_one_second();
            self.update_alarm();
        }
        self.tick_accum = budget;

        self.masked_irq()
    }

    /// Replay every `step(due)` with `due <= tick`. The caller must not let a
    /// deadline become overdue first: [`Self::step`] then rounds differently.
    pub(crate) fn advance_to(&mut self, tick: Tick) {
        let Some(first) = self.next_due().filter(|due| *due <= tick) else {
            return;
        };
        let period = self.ticks_per_second();
        let extra = (tick.0 - first.0) / period;
        let last = Tick(first.0 + extra * period);
        if self.alarm_enabled() {
            self.step(last);
            return;
        }
        self.last_step_tick = last;
        let mut seconds = 1 + extra + self.tick_accum / period;
        self.tick_accum = 0;
        // Out-of-range SETUP seconds roll over on the first increment.
        loop {
            let to_minute = u64::from(60 - self.now.second.min(59));
            if seconds < to_minute {
                self.now.second += seconds as u8;
                break;
            }
            seconds -= to_minute;
            self.now.second = 59;
            self.tick_one_second();
        }
    }

    /// The next second boundary, if crossing it could raise the interrupt.
    /// Other boundaries can be replayed later by [`Self::advance_to`].
    #[inline]
    pub(crate) fn irq_deadline(&self) -> Option<Tick> {
        if self.has_irq_enabled() && self.alarm_enabled() {
            self.next_due()
        } else {
            None
        }
    }

    /// Tick at which the RTC next needs servicing (next second boundary).
    /// Returns `None` when the RTC is disabled.
    pub fn next_due(&self) -> Option<Tick> {
        if !self.enabled || self.source == 0 {
            return None;
        }
        let period = self.ticks_per_second();
        let remaining = period - (self.tick_accum % period);
        Some(Tick(self.last_step_tick.0.saturating_add(remaining)))
    }

    /// Whether the RTC has any interrupt-enable / force bit set. Lets
    /// `system.rs` skip IRQ settling when the RTC can't possibly interrupt.
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.inte != 0 || self.intf != 0
    }

    /// Whether the RTC is currently running (CTRL.RTC_ACTIVE).
    #[inline]
    pub fn is_active(&self) -> bool {
        self.active
    }

    fn masked_irq(&self) -> u32 {
        ((self.raw_ints | self.intf) & self.inte) & INT_RTC
    }

    // -----------------------------------------------------------------------
    // Register access
    // -----------------------------------------------------------------------

    /// Non-destructive register read for the debugger.
    pub fn debug_read(&self, offset: u32) -> u32 {
        match offset {
            0x00 => self.clkdiv_m1 as u32,
            0x04 => self.setup0_raw,
            0x08 => self.setup1_raw,
            0x0C => {
                let mut v = 0;
                if self.enabled {
                    v |= CTRL_RTC_ENABLE;
                }
                if self.active {
                    v |= CTRL_RTC_ACTIVE;
                }
                v
            }
            0x10 => {
                let mut v = self.irq_setup0;
                if self.irq_setup0 & MATCH_ENABLE != 0 {
                    v |= IRQ0_MATCH_ACTIVE;
                } else {
                    v &= !IRQ0_MATCH_ACTIVE;
                }
                v
            }
            0x14 => self.irq_setup1,
            0x18 => self.now.to_setup0(),
            0x1C => self.now.to_setup1(),
            0x20 => self.raw_ints & INT_RTC,
            0x24 => self.inte,
            0x28 => self.intf,
            0x2C => self.masked_irq(),
            _ => 0,
        }
    }

    /// CPU read.
    pub fn read(&self, offset: u32) -> u32 {
        // All RTC reads are non-destructive; mirror debug_read.
        self.debug_read(offset)
    }

    /// CPU write. `now` is the current virtual tick; used to align the
    /// per-second pacing when CTRL.RTC_ENABLE flips.
    pub fn write(&mut self, now: Tick, offset: u32, value: u32) {
        match offset {
            0x00 => {
                self.clkdiv_m1 = (value & 0xFFFF) as u16;
            }
            0x04 => {
                self.setup0_raw = value & 0x00FF_FF1F;
                self.setup_pending.apply_setup0(value);
            }
            0x08 => {
                self.setup1_raw = value & 0x07_1F_3F_3F;
                self.setup_pending.apply_setup1(value);
            }
            0x0C => {
                // CTRL.LOAD: latch pending SETUP into running calendar.
                // Real hardware requires the RTC to be disabled first; we
                // honour that (LOAD while enabled is a no-op for the
                // calendar, matching the datasheet's "MUST be disabled").
                if value & CTRL_LOAD != 0 && !self.enabled {
                    self.now = self.setup_pending;
                    // Re-evaluate alarm against the freshly-loaded calendar.
                    self.update_alarm();
                }
                let want_enabled = value & CTRL_RTC_ENABLE != 0;
                if want_enabled && !self.enabled {
                    self.tick_accum = 0;
                    self.last_step_tick = now.max(self.last_step_tick);
                }
                self.enabled = want_enabled;
                self.active = want_enabled;
            }
            0x10 => {
                // MATCH_ACTIVE is RO; the rest is RW.
                if self.irq_setup0 & MATCH_ENABLE != 0 && value & MATCH_ENABLE == 0 {
                    self.raw_ints = 0;
                    self.match_active = false;
                }
                self.irq_setup0 = value & !IRQ0_MATCH_ACTIVE;
                // Re-evaluate the alarm match condition.
                self.update_alarm();
            }
            0x14 => {
                self.irq_setup1 = value;
                self.update_alarm();
            }
            0x18 | 0x1C => { /* RTC_0/RTC_1 are RO */ }
            0x20 => {
                // INTR is W1C for the alarm latch.
                if value & INT_RTC != 0 {
                    self.raw_ints &= !INT_RTC;
                }
            }
            0x24 => self.inte = value & INT_RTC,
            0x28 => self.intf = value & INT_RTC,
            0x2C => { /* INTS is RO */ }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a SETUP_0 word from year/month/day.
    /// Datasheet field layout: year[23:12] | month[11:8] | day[4:0].
    fn setup0(year: u16, month: u8, day: u8) -> u32 {
        ((year as u32) << 12) | ((month as u32) << 8) | (day as u32)
    }

    /// Build a SETUP_1 word from dotw/hour/min/sec.
    fn setup1(dotw: u8, hour: u8, minute: u8, sec: u8) -> u32 {
        ((dotw as u32) << 24) | ((hour as u32) << 16) | ((minute as u32) << 8) | (sec as u32)
    }

    /// Helper: program the calendar via SETUP_0/SETUP_1 + LOAD + ENABLE.
    /// Calendar fields are passed positionally for compact test cases.
    #[allow(clippy::too_many_arguments)]
    fn program(
        rtc: &mut Rtc,
        clkdiv_m1: u16,
        year: u16,
        month: u8,
        day: u8,
        dotw: u8,
        hour: u8,
        minute: u8,
        sec: u8,
    ) {
        rtc.write(Tick(0), 0x00, clkdiv_m1 as u32);
        rtc.write(Tick(0), 0x04, setup0(year, month, day));
        rtc.write(Tick(0), 0x08, setup1(dotw, hour, minute, sec));
        // LOAD must precede ENABLE: the datasheet requires the RTC to be
        // disabled when LOAD is written.
        rtc.write(Tick(0), 0x0C, CTRL_LOAD);
        rtc.write(Tick(0), 0x0C, CTRL_RTC_ENABLE);
    }

    proptest::proptest! {
        #[test]
        fn advance_matches_due_ticks(
            div in proptest::prop_oneof![0u16..10, 10..=u16::MAX],
            accum in 0u64..65536,
            year in proptest::prop_oneof![0u16..4096, proptest::sample::select(vec![1900, 2000, 2024, 4095])],
            month in proptest::prop_oneof![1u8..13, proptest::sample::select(vec![2,12])],
            day in 27u8..32,
            hour in 22u8..32, minute in 58u8..64, second in 56u8..64,
            alarm in proptest::prop_oneof![
                proptest::strategy::Just((0u32,0u32)),
                (0u32..1, (1u32<<28)..(1<<28)+60),
                (0u32..=u32::MAX, 0u32..=u32::MAX)
            ],
            ticks in 0u64..8192,
        ) {
            let mut rtc = Rtc::new();
            program(&mut rtc, div, year, month, day, 3, hour, minute, second);
            rtc.tick_accum = accum % rtc.ticks_per_second();
            rtc.write(Tick::ZERO, 0x10, alarm.0);
            rtc.write(Tick::ZERO, 0x14, alarm.1);
            let mut reference = rtc.clone();
            for t in 1..=ticks {
                if reference.next_due().is_some_and(|due| due <= Tick(t)) {
                    reference.step(Tick(t));
                }
            }
            rtc.advance_to(Tick(ticks));
            proptest::prop_assert_eq!(postcard::to_allocvec(&rtc).unwrap(), postcard::to_allocvec(&reference).unwrap());
        }
    }

    // ------- basic reset / register plumbing -------

    #[test]
    fn reset_state() {
        let rtc = Rtc::new();
        assert!(!rtc.is_active());
        assert!(!rtc.has_irq_enabled());
        // Everything reads zero at reset.
        for off in [0x00, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x2C] {
            assert_eq!(rtc.read(off), 0, "offset {:#04x} not zero at reset", off);
        }
    }

    #[test]
    fn clkdiv_round_trip() {
        let mut rtc = Rtc::new();
        rtc.write(Tick(0), 0x00, 0x1234);
        assert_eq!(rtc.read(0x00), 0x1234);
    }

    #[test]
    fn setup_round_trip_without_load_does_not_change_now() {
        let mut rtc = Rtc::new();
        rtc.write(Tick(0), 0x04, setup0(2024, 12, 25));
        rtc.write(Tick(0), 0x08, setup1(3, 10, 30, 45));
        // Stored in SETUP_0/SETUP_1 for read-back.
        assert_eq!(rtc.read(0x04), setup0(2024, 12, 25));
        assert_eq!(rtc.read(0x08), setup1(3, 10, 30, 45));
        // But the running calendar (RTC_0/RTC_1) is untouched.
        assert_eq!(rtc.read(0x18), 0);
        assert_eq!(rtc.read(0x1C), 0);
    }

    #[test]
    fn load_latches_setup_into_calendar() {
        let mut rtc = Rtc::new();
        rtc.write(Tick(0), 0x04, setup0(2024, 12, 25));
        rtc.write(Tick(0), 0x08, setup1(3, 10, 30, 45));
        rtc.write(Tick(0), 0x0C, CTRL_LOAD);
        assert_eq!(rtc.read(0x18), setup0(2024, 12, 25));
        assert_eq!(rtc.read(0x1C), setup1(3, 10, 30, 45));
    }

    #[test]
    fn load_while_enabled_is_ignored() {
        // Datasheet: LOAD requires the RTC to be disabled. Writing LOAD
        // while enabled must not change the running calendar.
        let mut rtc = Rtc::new();
        program(&mut rtc, 1, 2024, 1, 1, 0, 0, 0, 0);
        // Stage a new value, then try to LOAD while still enabled.
        rtc.write(Tick(0), 0x04, setup0(2099, 6, 6));
        rtc.write(Tick(0), 0x0C, CTRL_RTC_ENABLE | CTRL_LOAD);
        // Calendar still reads 2024-01-01.
        let rtc1 = rtc.read(0x18);
        assert_eq!((rtc1 >> 12) & 0xFFF, 2024);
    }

    #[test]
    fn enable_sets_active() {
        let mut rtc = Rtc::new();
        rtc.write(Tick(0), 0x0C, CTRL_RTC_ENABLE);
        assert!(rtc.is_active());
        assert_eq!(rtc.read(0x0C) & CTRL_RTC_ACTIVE, CTRL_RTC_ACTIVE);
    }

    #[test]
    fn disable_clears_active_and_stops_advancing() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 1, 2024, 1, 1, 0, 0, 0, 0);
        // Advance a few seconds.
        rtc.step(Tick(10));
        let snap = rtc.read(0x1C);
        assert!(snap & 0x3F > 0, "expected SEC to have advanced");
        // Disable.
        rtc.write(Tick(10), 0x0C, 0);
        assert!(!rtc.is_active());
        let before = rtc.read(0x1C);
        // Further ticks must not advance.
        rtc.step(Tick(10_000));
        assert_eq!(rtc.read(0x1C), before);
    }

    // ------- per-second advancement -------

    #[test]
    fn one_second_advances_after_clkdiv_m1_plus_one_ticks() {
        let mut rtc = Rtc::new();
        // CLKDIV_M1 = 3 → period = 4 ticks per second.
        program(&mut rtc, 3, 2024, 1, 1, 0, 0, 0, 0);
        rtc.step(Tick(3));
        assert_eq!(rtc.read(0x1C) & 0x3F, 0, "no rollover before period");
        rtc.step(Tick(4));
        assert_eq!(rtc.read(0x1C) & 0x3F, 1, "second after exactly period");
    }

    #[test]
    fn clkdiv_zero_gives_one_tick_per_second() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 0, 0, 0, 0);
        rtc.step(Tick(1));
        assert_eq!(rtc.read(0x1C) & 0x3F, 1);
        rtc.step(Tick(5));
        assert_eq!(rtc.read(0x1C) & 0x3F, 5);
    }

    #[test]
    fn next_due_predicts_next_second_boundary() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 9, 2024, 1, 1, 0, 0, 0, 0); // period = 10
        assert_eq!(rtc.next_due(), Some(Tick(10)));
        rtc.step(Tick(3));
        assert_eq!(rtc.next_due(), Some(Tick(10)));
        rtc.step(Tick(10));
        // After the rollover, next boundary is at tick 20.
        assert_eq!(rtc.next_due(), Some(Tick(20)));
    }

    #[test]
    fn next_due_none_when_disabled() {
        let rtc = Rtc::new();
        assert_eq!(rtc.next_due(), None);
    }

    // ------- roll-overs -------

    #[test]
    fn minute_rollover() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 0, 0, 0, 59);
        rtc.step(Tick(1));
        let v = rtc.read(0x1C);
        assert_eq!(v & 0x3F, 0); // sec
        assert_eq!((v >> 8) & 0x3F, 1); // min
    }

    #[test]
    fn hour_rollover() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 0, 0, 59, 59);
        rtc.step(Tick(1));
        let v = rtc.read(0x1C);
        assert_eq!(v & 0x3F, 0);
        assert_eq!((v >> 8) & 0x3F, 0);
        assert_eq!((v >> 16) & 0x1F, 1);
    }

    #[test]
    fn day_rollover_31_day_month() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 31, 0, 23, 59, 59);
        rtc.step(Tick(1));
        let r1 = rtc.read(0x18);
        assert_eq!(r1 & 0x1F, 1, "day → 1");
        assert_eq!((r1 >> 8) & 0xF, 2, "month → 2");
        let r0 = rtc.read(0x1C);
        assert_eq!(r0 & 0x3F, 0);
        assert_eq!((r0 >> 16) & 0x1F, 0);
    }

    #[test]
    fn day_rollover_30_day_month() {
        let mut rtc = Rtc::new();
        // April has 30 days.
        program(&mut rtc, 0, 2024, 4, 30, 0, 23, 59, 59);
        rtc.step(Tick(1));
        let r1 = rtc.read(0x18);
        assert_eq!(r1 & 0x1F, 1);
        assert_eq!((r1 >> 8) & 0xF, 5);
    }

    #[test]
    fn leap_year_february_has_29_days() {
        // 2024 is a leap year: Feb 29 → Feb 29 23:59:59 + 1s → Mar 1.
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 2, 28, 0, 23, 59, 59);
        rtc.step(Tick(1));
        let r1 = rtc.read(0x18);
        assert_eq!(r1 & 0x1F, 29, "leap Feb 28 → 29, not Mar 1");
        // One more day.
        rtc.step(Tick(60 * 60 * 24 + 1));
        let r1 = rtc.read(0x18);
        assert_eq!((r1 >> 8) & 0xF, 3, "Feb 29 → Mar 1");
        assert_eq!(r1 & 0x1F, 1);
    }

    #[test]
    fn non_leap_year_february_has_28_days() {
        // 2023 is NOT a leap year.
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2023, 2, 28, 0, 23, 59, 59);
        rtc.step(Tick(1));
        let r1 = rtc.read(0x18);
        assert_eq!((r1 >> 8) & 0xF, 3);
        assert_eq!(r1 & 0x1F, 1);
    }

    #[test]
    fn century_non_leap_year() {
        // 2100 is divisible by 100 but not 400 → NOT a leap year.
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2100, 2, 28, 0, 23, 59, 59);
        rtc.step(Tick(1));
        let r1 = rtc.read(0x18);
        assert_eq!((r1 >> 8) & 0xF, 3);
    }

    #[test]
    fn quadricentennial_leap_year() {
        // 2000 is divisible by 400 → leap year.
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2000, 2, 28, 0, 23, 59, 59);
        rtc.step(Tick(1));
        let r1 = rtc.read(0x18);
        assert_eq!(r1 & 0x1F, 29);
    }

    #[test]
    fn year_rollover_with_12bit_wrap() {
        let mut rtc = Rtc::new();
        // Dec 31 2024 23:59:59 → Jan 1 2025.
        program(&mut rtc, 0, 2024, 12, 31, 0, 23, 59, 59);
        rtc.step(Tick(1));
        let r1 = rtc.read(0x18);
        assert_eq!((r1 >> 12) & 0xFFF, 2025);
        assert_eq!((r1 >> 8) & 0xF, 1);
        assert_eq!(r1 & 0x1F, 1);
    }

    #[test]
    fn dotw_not_auto_advanced() {
        // Datasheet: DOTW is user-maintained. Crossing midnight must NOT
        // change DOTW on its own.
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 1, 23, 59, 59); // Monday
        rtc.step(Tick(1));
        let r0 = rtc.read(0x1C);
        assert_eq!((r0 >> 24) & 0x7, 1, "DOTW preserved across midnight");
    }

    // ------- alarm match -------

    #[test]
    fn alarm_full_match_fires_interrupt() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 0, 0, 0, 0);
        // Arm: match year=2024 month=1 day=1 dotw=0 hour=0 min=0 sec=3.
        // Write SETUP_1 (with SEC enable) first so the partial config never
        // momentarily matches the current time (sec=0). Then SETUP_0 (all
        // year/month/day enables → already match), then clear any spurious
        // latch from the partial-config interval before enabling the IRQ.
        let irq0 = MATCH_ENABLE
            | IRQ0_YEAR_ENA
            | IRQ0_MONTH_ENA
            | IRQ0_DAY_ENA
            | (2024 << 12)
            | (1 << 8)
            | 1;
        let irq1 = IRQ1_DOTW_ENA | IRQ1_HOUR_ENA | IRQ1_MIN_ENA | IRQ1_SEC_ENA | 3;
        rtc.write(Tick(0), 0x14, irq1);
        rtc.write(Tick(0), 0x10, irq0);
        rtc.write(Tick(0), 0x20, INT_RTC); // clear INTR latch
        rtc.write(Tick(0), 0x24, INT_RTC); // INTE

        // Not yet at 0:0:3.
        let fired = rtc.step(Tick(2));
        assert_eq!(fired, 0);
        // At 0:0:3 the match latches and INT.RTC fires.
        let fired = rtc.step(Tick(3));
        assert_eq!(fired, INT_RTC);
        assert_eq!(rtc.read(0x20), INT_RTC);
        assert_eq!(rtc.read(0x2C), INT_RTC);

        assert!(rtc.read(0x10) & IRQ0_MATCH_ACTIVE != 0);
    }

    #[test]
    fn alarm_sec_only_mask_fires_each_minute_on_target_sec() {
        // Only SEC enable → match every minute when sec == target.
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 0, 0, 0, 0);
        rtc.write(Tick(0), 0x10, MATCH_ENABLE);
        rtc.write(Tick(0), 0x14, IRQ1_SEC_ENA | 5);
        rtc.write(Tick(0), 0x24, INT_RTC);

        // First fire at sec=5.
        rtc.step(Tick(5));
        assert_eq!(rtc.read(0x2C), INT_RTC);
        // Clear INTR via W1C.
        rtc.write(Tick(5), 0x20, INT_RTC);
        assert_eq!(rtc.read(0x2C), 0);
        // Next match at sec=5 again → 60s later (must cross out of the
        // match window first so the 0→1 edge re-triggers).
        rtc.step(Tick(65));
        assert_eq!(rtc.read(0x2C), INT_RTC, "next match at next minute's sec=5");
    }

    #[test]
    fn alarm_no_enable_bits_never_fires() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 0, 0, 0, 0);
        rtc.write(Tick(0), 0x24, INT_RTC);
        // No enable bits set in IRQ_SETUP_0/1 → never match.
        rtc.step(Tick(120));
        assert_eq!(rtc.read(0x20), 0);
        assert_eq!(rtc.read(0x2C), 0);
    }

    #[test]
    fn alarm_match_does_not_re_latch_without_edge() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 0, 0, 0, 0);
        rtc.write(Tick(0), 0x10, MATCH_ENABLE);
        rtc.write(Tick(0), 0x14, IRQ1_SEC_ENA | 1);
        rtc.write(Tick(0), 0x24, INT_RTC);
        rtc.step(Tick(1));
        assert_eq!(rtc.read(0x20), INT_RTC);
        // Clear it.
        rtc.write(Tick(1), 0x20, INT_RTC);
        assert_eq!(rtc.read(0x20), 0);
        // Stepping again without advancing a second must NOT re-latch.
        rtc.step(Tick(1));
        assert_eq!(rtc.read(0x20), 0, "match level held → no spurious re-latch");
    }

    #[test]
    fn intf_forces_interrupt() {
        let mut rtc = Rtc::new();
        rtc.write(Tick(0), 0x24, INT_RTC); // INTE
        rtc.write(Tick(0), 0x28, INT_RTC); // INTF
        assert_eq!(rtc.read(0x2C), INT_RTC);
    }

    #[test]
    fn has_irq_enabled_reflects_inte_or_intf() {
        let mut rtc = Rtc::new();
        assert!(!rtc.has_irq_enabled());
        rtc.write(Tick(0), 0x24, INT_RTC);
        assert!(rtc.has_irq_enabled());
        rtc.write(Tick(0), 0x24, 0);
        assert!(!rtc.has_irq_enabled());
        rtc.write(Tick(0), 0x28, INT_RTC);
        assert!(rtc.has_irq_enabled());
    }

    #[test]
    fn intr_write_1_to_clear() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 1, 1, 0, 0, 0, 0);
        rtc.write(Tick(0), 0x10, MATCH_ENABLE);
        rtc.write(Tick(0), 0x14, IRQ1_SEC_ENA | 1);
        rtc.write(Tick(0), 0x24, INT_RTC);
        rtc.step(Tick(1));
        assert_eq!(rtc.read(0x20), INT_RTC);
        rtc.write(Tick(1), 0x20, INT_RTC);
        assert_eq!(rtc.read(0x20), 0);
    }

    // ------- determinism -------

    #[test]
    fn step_in_one_call_vs_many_calls_is_identical() {
        // The RTC must produce the same calendar regardless of how the
        // virtual-time delta is split across step() calls.
        let mut a = Rtc::new();
        let mut b = Rtc::new();
        program(&mut a, 4, 2024, 2, 27, 0, 23, 58, 30); // period = 5
        program(&mut b, 4, 2024, 2, 27, 0, 23, 58, 30);

        // Advance a in one big step.
        a.step(Tick(5 * 4000));
        // Advance b in many small steps.
        for i in 1..=4000 {
            b.step(Tick(5 * i));
        }
        assert_eq!(a.read(0x18), b.read(0x18));
        assert_eq!(a.read(0x1C), b.read(0x1C));
    }

    // ------- regression: SETUP_0 / RTC_1 YEAR field bit-position (23:12) -------
    //
    // RP2040 datasheet §4.8 specifies SETUP_0 / RTC_1 layout as
    //   year[23:12] | month[11:8] | day[4:0]
    // The pico-sdk and PAC crates write `year << 12`, so a model that
    // (incorrectly) used `year << 16` would ignore the firmware's year and
    // also corrupt unused upper bits. These tests pin the layout to the
    // datasheet so the regression cannot creep back in.

    #[test]
    fn setup0_year_uses_bits_23_to_12() {
        // SDK-style write: year shifted into bits 23:12, month into 11:8,
        // day into 4:0. After LOAD, RTC_1 must read back the same layout.
        let mut rtc = Rtc::new();
        let year: u32 = 2024;
        let month: u32 = 12;
        let day: u32 = 25;
        let raw = (year << 12) | (month << 8) | day;
        rtc.write(Tick(0), 0x04, raw);
        rtc.write(Tick(0), 0x0C, CTRL_LOAD);
        let rtc1 = rtc.read(0x18);
        assert_eq!(
            (rtc1 >> 12) & 0xFFF,
            year,
            "YEAR must read back from bits 23:12, not 27:16"
        );
        assert_eq!((rtc1 >> 8) & 0xF, month, "MONTH must read back from 11:8");
        assert_eq!(rtc1 & 0x1F, day, "DAY must read back from 4:0");
        // Bits above 23 are unused by the field layout; the running calendar
        // RTC_1 read must not surface stray bits there.
        assert_eq!(rtc1 & 0xFF00_0000, 0, "RTC_1 must not set bits above 23");
    }

    #[test]
    fn setup0_raw_readback_masks_to_field_layout() {
        // SETUP_0 read-back retains only the documented fields:
        // year[23:12], month[11:8], day[4:0] → mask 0x00FF_FF1F.
        let mut rtc = Rtc::new();
        // Write all-ones; only mask bits should survive in the read-back.
        rtc.write(Tick(0), 0x04, 0xFFFF_FFFF);
        assert_eq!(rtc.read(0x04), 0x00FF_FF1F);
    }

    #[test]
    fn year_rollover_visible_in_correct_bit_position() {
        // Dec 31 2024 23:59:59 → Jan 1 2025, with YEAR readable at bits 23:12.
        let mut rtc = Rtc::new();
        // Use the SDK-style raw layout directly (don't rely on the helper)
        // to make the bit-position contract explicit in the regression test.
        rtc.write(Tick(0), 0x00, 0); // period = 1 tick/sec
        rtc.write(Tick(0), 0x04, (2024u32 << 12) | (12u32 << 8) | 31);
        rtc.write(Tick(0), 0x08, (23u32 << 16) | (59u32 << 8) | 59);
        rtc.write(Tick(0), 0x0C, CTRL_LOAD);
        rtc.write(Tick(0), 0x0C, CTRL_RTC_ENABLE);
        rtc.step(Tick(1));
        let r1 = rtc.read(0x18);
        assert_eq!(
            (r1 >> 12) & 0xFFF,
            2025,
            "year rolled over and reads at 23:12"
        );
        assert_eq!((r1 >> 8) & 0xF, 1, "month → 1");
        assert_eq!(r1 & 0x1F, 1, "day → 1");
        // Stray bits above 23 must remain clear.
        assert_eq!(r1 & 0xFF00_0000, 0);
    }

    #[test]
    fn year_based_alarm_match_uses_setup0_bits_23_to_12() {
        // Program the calendar so it will roll into year=2025, then arm an
        // alarm on year=2025 (only YEAR enable). The match must fire as soon
        // as the running calendar's year (decoded from bits 23:12) equals
        // the alarm's year (encoded at IRQ_SETUP_0 bits 23:12).
        let mut rtc = Rtc::new();
        rtc.write(Tick(0), 0x00, 0); // period = 1 tick/sec
        // 2024-12-31 23:59:59 via SDK-style layout.
        rtc.write(Tick(0), 0x04, (2024u32 << 12) | (12u32 << 8) | 31);
        rtc.write(Tick(0), 0x08, (23u32 << 16) | (59u32 << 8) | 59);
        rtc.write(Tick(0), 0x0C, CTRL_LOAD);
        rtc.write(Tick(0), 0x0C, CTRL_RTC_ENABLE);

        // Arm alarm on year=2025 only (no other enables).
        rtc.write(
            Tick(0),
            0x10,
            MATCH_ENABLE | IRQ0_YEAR_ENA | (2025u32 << 12),
        );
        // Clear any spurious latch from the config window, then enable INTE.
        rtc.write(Tick(0), 0x20, INT_RTC);
        rtc.write(Tick(0), 0x24, INT_RTC);

        // One tick → year rolls to 2025, alarm match latches.
        let fired = rtc.step(Tick(1));
        assert_eq!(
            fired, INT_RTC,
            "year-based alarm must match once the calendar's year matches the SETUP value"
        );
        let r1 = rtc.read(0x18);
        assert_eq!((r1 >> 12) & 0xFFF, 2025);
    }

    #[test]
    fn debug_read_matches_read() {
        let mut rtc = Rtc::new();
        program(&mut rtc, 0, 2024, 6, 15, 4, 12, 34, 56);
        rtc.step(Tick(10));
        for off in [
            0x00, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x24, 0x28, 0x2C,
        ] {
            assert_eq!(rtc.read(off), rtc.debug_read(off), "offset {:#04x}", off);
        }
    }
}
