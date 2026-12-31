//! RP2350 TIMER peripheral (TIMER0 @ 0x400b0000, TIMER1 @ 0x400b8000).
//!
//! 64-bit microsecond counter with 4 alarms. Two independent instances on
//! RP2350 (RP2040 had a single TIMER block). Register layout is the
//! RP2040 TIMER block plus two new control registers:
//!
//! Registers (offset relative to per-instance base):
//! - TIMEHW   (0x00) — Write high half of the 64-bit counter
//! - TIMELW   (0x04) — Write low half (also latches the prior TIMEHW write)
//! - TIMEHR   (0x08) — Read high half (latched by the preceding TIMELR read)
//! - TIMELR   (0x0C) — Read low half (latches high half into TIMEHR)
//! - ALARM0-3 (0x10..0x1C) — Per-alarm match value (writing also arms)
//! - ARMED    (0x20) — Per-alarm armed bitmask (write-1-to-disarm)
//! - TIMERAWH (0x24) — Read high half without latching
//! - TIMERAWL (0x28) — Read low half without latching
//! - DBGPAUSE (0x2C) — Pause counter when CPU is in debug halt (stubbed)
//! - PAUSE (0x30) — Pause counter (stubbed: not modeled)
//! - LOCKED   (0x34) — RP2350-only: latch lock (writing 1 latches)
//! - SOURCE   (0x38) — RP2350-only: tick source select (0 = TICK reference)
//! - INTR     (0x3C) — Raw interrupt status (write-1-to-clear)
//! - INTE     (0x40) — Interrupt enable
//! - INTF     (0x44) — Interrupt force
//! - INTS     (0x48) — Masked interrupt status (read-only)
//!
//! Register offset note: on RP2350 the two new control registers LOCKED and
//! SOURCE were inserted *before* the interrupt block, shifting INTR/INTE/INTF/
//! INTS by +8 bytes relative to the RP2040 layout. Verified against the
//! official pico-sdk header
//! `pico-sdk/src/rp2350/hardware_regs/include/hardware/regs/timer.h`.
//! See the `register_offsets_match_rp2350_datasheet` regression test below.
//!
//! IRQ wiring (NVIC) is not implemented. For now the peripheral
//! reports fired alarms as a bitmask and exposes INTS for inspection.

use mimop::time::Tick;
use mimop_rp_common::write_kind::WriteKind;

/// TIMER0 base address (RP2350 datasheet §12.8).
pub const TIMER0_BASE: u32 = 0x400b_0000;
/// TIMER1 base address (RP2350 datasheet §12.8).
pub const TIMER1_BASE: u32 = 0x400b_8000;
/// Per-instance register window size.
pub const TIMER_SIZE: u32 = 0x4000;

/// RP2350 system clock used by the virtual-time → microsecond conversion.
/// 150 MHz on Pico 2 (RP2350 datasheet §8.1). The microsecond counter still
/// ticks at 1 MHz; we just need the integer divisor to be exact.
/// RP2350 default system clock (datasheet §8.1: 150 MHz after `clocks_init`).
///
/// Also the unit of `Tick`, so peripherals converting wire time to ticks
/// (e.g. the PL011 paced RX path) share it.
pub const SYS_CLK_HZ: u64 = 150_000_000;
const TICKS_PER_US: u64 = SYS_CLK_HZ / 1_000_000;

// Register offsets (per RP2350 pico-sdk hardware_regs/timer.h).
// Kept as private consts so the match arms and the regression test share
// one source of truth.
pub(crate) const REG_TIMEHW: u32 = 0x00;
pub(crate) const REG_TIMELW: u32 = 0x04;
pub(crate) const REG_TIMEHR: u32 = 0x08;
pub(crate) const REG_TIMELR: u32 = 0x0C;
pub(crate) const REG_ALARM0: u32 = 0x10;
pub(crate) const REG_ALARM3: u32 = 0x1C;
pub(crate) const REG_ARMED: u32 = 0x20;
pub(crate) const REG_TIMERAWH: u32 = 0x24;
pub(crate) const REG_TIMERAWL: u32 = 0x28;
pub(crate) const REG_DBGPAUSE: u32 = 0x2C;
pub(crate) const REG_PAUSE: u32 = 0x30;
pub(crate) const REG_LOCKED: u32 = 0x34;
pub(crate) const REG_SOURCE: u32 = 0x38;
pub(crate) const REG_INTR: u32 = 0x3C;
pub(crate) const REG_INTE: u32 = 0x40;
pub(crate) const REG_INTF: u32 = 0x44;
pub(crate) const REG_INTS: u32 = 0x48;

/// Single TIMER instance. RP2350 has two of these (TIMER0/TIMER1) and they
/// are entirely independent: distinct counter offsets, alarms, interrupts.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Timer {
    pub(crate) stopped: u64,
    /// Counter offset (us): `current_us = tick_to_us(tick) + offset`.
    /// Wraps at i64 width — software typically only writes small offsets.
    offset: i64,
    /// High half latched by the previous TIMELR read (for atomic 64-bit read).
    latched_high: u32,
    /// ALARM0..3 target values (low half of the microsecond counter).
    alarm: [u32; 4],
    /// Counter-low value captured when each alarm was last armed. Used together
    /// with the alarm target to do 32-bit wrap-modulo "fire when reached"
    /// comparison: alarm i fires once `(current_low - armed_at_low[i])` exceeds
    /// `(target - armed_at_low[i])` in u32 wrap arithmetic. Without this an
    /// alarm armed at `current_low = 0xFFFF_FFF0` with `target = 0x10` would
    /// fire immediately under a naive `current >= target` check.
    armed_at_low: [u32; 4],
    /// Bitmask of currently armed alarms (bits 0..3).
    armed: u8,
    /// INTE mask (bits 0..3).
    inte: u8,
    /// INTF force (bits 0..3).
    intf: u8,
    /// Raw interrupt status — set when an armed alarm matches; cleared by INTR W1C.
    raw_ints: u8,
    /// RP2350 LOCKED register. Once 1, writes to TIMEHW/TIMELW are dropped.
    /// (Reset value is 0 per datasheet.) Stays 1 until reset.
    locked: bool,
    /// RP2350 SOURCE register (0 = TICK reference, 1 = system clock).
    /// Functionally inert here — both sources produce the same 1 MHz tick
    /// in our virtual time model. Stored so reads round-trip exactly.
    source: u32,
    /// Pending TIMEHW write — TIMEHW is staged: the high half buffered here is
    /// not visible on the counter until a subsequent TIMELW write commits the
    /// 64-bit pair atomically. Cleared on commit. See datasheet §12.8.
    timehw_pending: Option<u32>,
}

impl Timer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resetting the counter leaves the shared clock phase intact.
    pub fn reset_at(&mut self, now: Tick) {
        *self = Self {
            stopped: self.stopped,
            offset: -(Self::tick_to_us(Tick(now.0.saturating_sub(self.stopped))) as i64),
            ..Self::new()
        };
    }

    fn tick_to_us(tick: Tick) -> u64 {
        tick.0 / TICKS_PER_US
    }

    pub(crate) fn next_increment(&self, now: u64) -> u64 {
        now.saturating_add(TICKS_PER_US - now.saturating_sub(self.stopped) % TICKS_PER_US)
    }
    fn current_us(&self, tick: Tick) -> u64 {
        (Self::tick_to_us(Tick(tick.0.saturating_sub(self.stopped))) as i64 + self.offset) as u64
    }

    /// Non-destructive debug read. Mirrors `read()` without side effects:
    /// TIMELR does not latch TIMEHR, and TIMEHR returns the live high half
    /// rather than the (possibly stale) latched value.
    pub fn debug_read(&self, tick: Tick, offset: u32) -> u32 {
        match offset {
            REG_TIMEHR => (self.current_us(tick) >> 32) as u32,
            REG_TIMELR => self.current_us(tick) as u32,
            REG_TIMERAWH => (self.current_us(tick) >> 32) as u32,
            REG_TIMERAWL => self.current_us(tick) as u32,
            REG_ALARM0..=REG_ALARM3 if (offset & 3) == 0 => {
                let idx = ((offset - REG_ALARM0) / 4) as usize;
                self.alarm[idx]
            }
            REG_ARMED => self.armed as u32,
            REG_LOCKED => self.locked as u32,
            REG_SOURCE => self.source,
            REG_INTR => self.raw_ints as u32,
            REG_INTE => self.inte as u32,
            REG_INTF => self.intf as u32,
            REG_INTS => ((self.raw_ints | self.intf) & self.inte) as u32,
            _ => 0,
        }
    }

    /// Read a TIMER register. `offset` is relative to the per-instance base.
    pub fn read(&mut self, tick: Tick, offset: u32) -> u32 {
        match offset {
            REG_TIMEHR => {
                // TIMEHR: latched high (populated by the prior TIMELR read).
                self.latched_high
            }
            REG_TIMELR => {
                // TIMELR: read low half and latch high half into TIMEHR for
                // the next read.
                let us = self.current_us(tick);
                self.latched_high = (us >> 32) as u32;
                us as u32
            }
            REG_TIMERAWH => (self.current_us(tick) >> 32) as u32,
            REG_TIMERAWL => self.current_us(tick) as u32,
            REG_ALARM0..=REG_ALARM3 if (offset & 3) == 0 => {
                let idx = ((offset - REG_ALARM0) / 4) as usize;
                self.alarm[idx]
            }
            REG_ARMED => self.armed as u32,
            REG_LOCKED => self.locked as u32,
            REG_SOURCE => self.source,
            REG_INTR => self.raw_ints as u32,
            REG_INTE => self.inte as u32,
            REG_INTF => self.intf as u32,
            REG_INTS => ((self.raw_ints | self.intf) & self.inte) as u32,
            _ => 0,
        }
    }

    /// Write a TIMER register. `offset` is relative to the per-instance base.
    pub fn write(&mut self, tick: Tick, offset: u32, value: u32) {
        match offset {
            REG_TIMEHW => {
                // TIMEHW is *staged*: the new high half is buffered and only
                // takes effect when the next TIMELW write commits the full
                // 64-bit value atomically (datasheet §12.8). Until then,
                // TIMEHR/LR/RAWH/RAWL must still observe the previous counter.
                if self.locked {
                    return;
                }
                self.timehw_pending = Some(value);
            }
            REG_TIMELW => {
                // TIMELW: commit the (TIMEHW_pending, TIMELW) 64-bit pair.
                // If no TIMEHW was staged, retain the current high half so
                // that a lone TIMELW write modifies only the low half.
                if self.locked {
                    return;
                }
                let high = match self.timehw_pending.take() {
                    Some(h) => h,
                    None => (self.current_us(tick) >> 32) as u32,
                };
                let new_time = ((high as u64) << 32) | (value as u64);
                self.offset = new_time as i64
                    - Self::tick_to_us(Tick(tick.0.saturating_sub(self.stopped))) as i64;
            }
            REG_ALARM0..=REG_ALARM3 if (offset & 3) == 0 => {
                let idx = ((offset - REG_ALARM0) / 4) as usize;
                self.alarm[idx] = value;
                self.armed |= 1 << idx;
                // Capture the counter's low half at arming time for 32-bit
                // wrap-modulo match comparison in `step`/`next_due`.
                self.armed_at_low[idx] = self.current_us(tick) as u32;
                // Arming clears any stale raw interrupt for the same alarm.
                self.raw_ints &= !(1 << idx);
            }
            REG_ARMED => {
                // ARMED: write-1-to-disarm.
                self.armed &= !(value as u8 & 0x0F);
            }
            REG_DBGPAUSE | REG_PAUSE => {
                // DBGPAUSE / PAUSE: not modeled (deterministic virtual
                // time has no debug halt yet, and PAUSE is mostly cosmetic).
            }
            REG_LOCKED => {
                // LOCKED: once set, it stays set until reset. Writing 0 is a no-op.
                // Per pico-sdk timer.h this register's stated effect is "disables
                // write access to timer"; we currently gate TIMEHW/TIMELW only.
                // Tightening to all writes is a known limitation (see DESIGN.md
                // §10.9).
                if value & 1 != 0 {
                    self.locked = true;
                }
            }
            REG_SOURCE => {
                // SOURCE: low bit only on real silicon. Inert in our model
                // but kept for register round-trip.
                self.source = value & 1;
            }
            REG_INTR => {
                // INTR: write-1-to-clear.
                self.raw_ints &= !(value as u8 & 0x0F);
            }
            REG_INTE => self.inte = value as u8 & 0x0F,
            REG_INTF => self.intf = value as u8 & 0x0F,
            // REG_INTS is read-only.
            _ => {}
        }
    }

    /// APB atomic-alias write entry point. Most TIMER registers are plain
    /// data and tolerate generic read-modify-write (the bus computes the
    /// effective value and calls [`Self::write`]), but **INTR is W1C**: a
    /// bus-level RMW would compute `current & !value` and feed that back
    /// through a W1C write, which means the bits the caller actually wants
    /// to clear are *not* in the written value — so the clear silently
    /// fails. We sidestep this by interpreting the alias kind directly on
    /// the W1C register: regardless of SET/CLR/XOR alias, the natural
    /// "bits of interest" carried by the alias write are the value bits,
    /// and writing them through W1C clears those bits. Returns `true` if
    /// the write was consumed here; `false` lets the caller fall back to
    /// the generic RMW path for non-side-effect registers.
    pub fn alias_write(&mut self, tick: Tick, offset: u32, kind: WriteKind, value: u32) -> bool {
        if offset == REG_INTR {
            // For a W1C register the alias's atomic-RMW semantics collapse
            // to "clear the bits this write is about". The SET/CLR/XOR
            // distinction would only matter for a plain RW register; here
            // it would always produce the wrong effective value. Treat all
            // alias kinds as a direct W1C of the requested bits.
            let _ = kind; // semantics identical across alias kinds for W1C
            self.write(tick, REG_INTR, value);
            return true;
        }
        false
    }

    /// Advance the alarm machinery. Returns a bitmask of alarms that fired
    /// AND have INTE set — these are the IRQ lines that should be asserted
    /// once NVIC routing is wired up.
    pub fn step(&mut self, tick: Tick) -> u8 {
        let current_low = self.current_us(tick) as u32;
        let mut fired = 0u8;
        for i in 0..4 {
            if self.armed & (1 << i) == 0 {
                continue;
            }
            // 32-bit wrap-modulo match: alarm fires once the elapsed counter
            // delta since arming has reached/exceeded the target delta. This
            // handles the case where (target < armed_at_low) due to expected
            // counter wrap — a naive `current >= target` compare would fire
            // immediately, which is the bug being fixed.
            let elapsed = current_low.wrapping_sub(self.armed_at_low[i]);
            let target_delta = self.alarm[i].wrapping_sub(self.armed_at_low[i]);
            if elapsed >= target_delta {
                self.armed &= !(1 << i);
                self.raw_ints |= 1 << i;
                if self.inte & (1 << i) != 0 {
                    fired |= 1 << i;
                }
            }
        }
        fired
    }

    /// True if any alarm is currently armed.
    #[inline]
    pub fn has_armed_alarms(&self) -> bool {
        self.armed != 0
    }

    /// True if INTS could be non-zero. When false the system may skip the
    /// post-step IRQ settle for this peripheral entirely.
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.inte != 0 || self.intf != 0
    }

    /// Earliest tick at which an armed alarm will fire. Returns the current
    /// tick if an alarm is already past-due.
    pub fn next_due(&self, tick: Tick) -> Option<Tick> {
        if self.armed == 0 {
            return None;
        }
        let current_low = self.current_us(tick) as u32;
        let mut earliest_delta: Option<u32> = None;
        for i in 0..4 {
            if self.armed & (1 << i) == 0 {
                continue;
            }
            // Mirror `step`'s 32-bit wrap-modulo match: how many us remain
            // until `elapsed >= target_delta` becomes true?
            let elapsed = current_low.wrapping_sub(self.armed_at_low[i]);
            let target_delta = self.alarm[i].wrapping_sub(self.armed_at_low[i]);
            let remaining = target_delta.saturating_sub(elapsed);
            if remaining == 0 {
                return Some(tick);
            }
            match earliest_delta {
                None => earliest_delta = Some(remaining),
                Some(e) if remaining < e => earliest_delta = Some(remaining),
                _ => {}
            }
        }
        earliest_delta.map(|delta_us| {
            let delta_ticks = (delta_us as u64) * TICKS_PER_US;
            // A deadline past the end of virtual time saturates to
            // u64::MAX; it cannot be reached because `limit <= u64::MAX`.
            Tick(tick.0.saturating_add(delta_ticks))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick_at_us(us: u64) -> Tick {
        Tick(us * TICKS_PER_US)
    }

    #[test]
    fn initial_state_is_zero() {
        let mut t = Timer::new();
        let tick = Tick(0);
        assert_eq!(t.read(tick, REG_TIMELR), 0);
        assert_eq!(t.read(tick, REG_TIMEHR), 0);
        assert_eq!(t.read(tick, REG_ARMED), 0);
        assert_eq!(t.read(tick, REG_INTE), 0);
        assert_eq!(t.read(tick, REG_INTS), 0);
        assert!(!t.has_armed_alarms());
        assert!(!t.has_irq_enabled());
    }

    #[test]
    fn counter_advances_with_tick() {
        let mut t = Timer::new();
        assert_eq!(t.read(tick_at_us(1_000), REG_TIMERAWL), 1_000);
        assert_eq!(t.read(tick_at_us(1_234_567), REG_TIMERAWL), 1_234_567);
    }

    #[test]
    fn timehr_latches_on_timelr_read() {
        let mut t = Timer::new();
        let tick = tick_at_us(0x1_0000_0042);
        let low = t.read(tick, REG_TIMELR);
        let high = t.read(tick, REG_TIMEHR);
        assert_eq!(low, 0x0000_0042);
        assert_eq!(high, 0x0000_0001);
    }

    #[test]
    fn timerawh_does_not_latch() {
        let mut t = Timer::new();
        // Prime latched_high with a known stale value.
        let _ = t.read(tick_at_us(0x1_0000_0000), REG_TIMELR);
        // Raw read at a different time must not affect TIMEHR.
        let _ = t.read(tick_at_us(0x2_0000_0000), REG_TIMERAWH);
        assert_eq!(t.read(tick_at_us(0x2_0000_0000), REG_TIMEHR), 0x0000_0001);
    }

    #[test]
    fn writing_alarm_arms_and_clears_raw_int() {
        let mut t = Timer::new();
        // Pre-load raw_ints[0] via a fire-then-rearm sequence.
        t.write(Tick(0), REG_ALARM0, 100);
        t.write(Tick(0), REG_INTE, 1);
        t.step(tick_at_us(100));
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 1);

        // Re-arm — raw bit should clear, ARMED should re-set.
        t.write(tick_at_us(100), REG_ALARM0, 200);
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 0);
        assert_eq!(t.read(Tick(0), REG_ARMED) & 1, 1);
    }

    #[test]
    fn alarm_fires_when_due() {
        let mut t = Timer::new();
        t.write(Tick(0), REG_ALARM0, 100);
        t.write(Tick(0), REG_INTE, 1);

        // Not yet.
        assert_eq!(t.step(tick_at_us(99)), 0);
        assert_eq!(t.read(Tick(0), REG_ARMED) & 1, 1);

        // Fires.
        assert_eq!(t.step(tick_at_us(100)), 1);
        assert_eq!(t.read(Tick(0), REG_ARMED) & 1, 0);
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 1);
        assert_eq!(t.read(Tick(0), REG_INTS) & 1, 1);
    }

    #[test]
    fn alarm_fire_without_inte_does_not_report_irq() {
        let mut t = Timer::new();
        t.write(Tick(0), REG_ALARM0, 100);
        // INTE remains 0 — fired bitmask must be empty even though raw_ints sets.
        assert_eq!(t.step(tick_at_us(100)), 0);
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 1);
        assert_eq!(t.read(Tick(0), REG_INTS) & 1, 0);
    }

    #[test]
    fn intf_forces_ints() {
        let mut t = Timer::new();
        t.write(Tick(0), REG_INTE, 0x02); // INTE alarm1
        t.write(Tick(0), REG_INTF, 0x02); // INTF alarm1
        assert_eq!(t.read(Tick(0), REG_INTS) & 0x02, 0x02);
        // Without INTE, INTF alone must not show through INTS.
        t.write(Tick(0), REG_INTE, 0x00);
        assert_eq!(t.read(Tick(0), REG_INTS) & 0x02, 0);
    }

    #[test]
    fn intr_write_1_to_clear() {
        let mut t = Timer::new();
        t.write(Tick(0), REG_ALARM0, 100);
        t.write(Tick(0), REG_INTE, 0x0F);
        t.step(tick_at_us(100));
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 1);

        // Writing 0 to a bit must not clear it.
        t.write(Tick(0), REG_INTR, 0x0E);
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 1);

        // W1C.
        t.write(Tick(0), REG_INTR, 0x01);
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 0);
    }

    #[test]
    fn manual_disarm_via_armed_w1c() {
        let mut t = Timer::new();
        t.write(Tick(0), REG_ALARM0, 100);
        t.write(Tick(0), 0x14, 200);
        assert_eq!(t.read(Tick(0), REG_ARMED) & 0x03, 0x03);
        t.write(Tick(0), REG_ARMED, 0x01); // disarm alarm0 only
        assert_eq!(t.read(Tick(0), REG_ARMED) & 0x03, 0x02);
    }

    #[test]
    fn timehw_offsets_counter() {
        let mut t = Timer::new();
        // Jump counter forward to 1,000,000us.
        t.write(Tick(0), REG_TIMEHW, 0); // high = 0
        t.write(Tick(0), REG_TIMELW, 1_000_000); // low = 1M
        assert_eq!(t.read(Tick(0), REG_TIMERAWL), 1_000_000);
        // Time still advances from there.
        assert_eq!(t.read(tick_at_us(50), REG_TIMERAWL), 1_000_050);
    }

    #[test]
    fn locked_register_gates_time_writes() {
        let mut t = Timer::new();
        assert_eq!(t.read(Tick(0), REG_LOCKED), 0);
        t.write(Tick(0), REG_LOCKED, 1);
        assert_eq!(t.read(Tick(0), REG_LOCKED), 1);

        // Writes to TIMEHW/TIMELW are now dropped.
        t.write(Tick(0), REG_TIMEHW, 0xDEAD);
        t.write(Tick(0), REG_TIMELW, 0xBEEF);
        assert_eq!(t.read(Tick(0), REG_TIMERAWL), 0);

        // Writing 0 to LOCKED must NOT clear it.
        t.write(Tick(0), REG_LOCKED, 0);
        assert_eq!(t.read(Tick(0), REG_LOCKED), 1);
    }

    #[test]
    fn source_register_round_trips() {
        let mut t = Timer::new();
        assert_eq!(t.read(Tick(0), REG_SOURCE), 0);
        t.write(Tick(0), REG_SOURCE, 1);
        assert_eq!(t.read(Tick(0), REG_SOURCE), 1);
        // Only the low bit is wired.
        t.write(Tick(0), REG_SOURCE, 0xFFFF_FFFE);
        assert_eq!(t.read(Tick(0), REG_SOURCE), 0);
    }

    #[test]
    fn next_due_returns_alarm_tick() {
        let mut t = Timer::new();
        let now = tick_at_us(50);
        t.write(now, REG_ALARM0, 100);
        assert_eq!(t.next_due(now), Some(tick_at_us(100)));
    }

    #[test]
    fn next_due_picks_earliest() {
        let mut t = Timer::new();
        let now = tick_at_us(50);
        t.write(now, REG_ALARM0, 1_000);
        t.write(now, 0x14, 200);
        t.write(now, 0x18, 500);
        assert_eq!(t.next_due(now), Some(tick_at_us(200)));
    }

    #[test]
    fn next_due_none_when_no_alarms() {
        let t = Timer::new();
        assert_eq!(t.next_due(Tick(0)), None);
        assert_eq!(t.next_due(tick_at_us(1_000_000)), None);
    }

    #[test]
    fn next_due_returns_current_tick_when_past_due() {
        let mut t = Timer::new();
        // Set alarm at us=50 with current time = us=100.
        t.write(Tick(0), REG_ALARM0, 50);
        let now = tick_at_us(100);
        assert_eq!(t.next_due(now), Some(now));
    }

    #[test]
    fn debug_read_matches_read_without_side_effects() {
        let mut t = Timer::new();
        // Arm and partially-prime state.
        t.write(Tick(0), REG_ALARM0, 100);
        t.write(Tick(0), REG_INTE, 1);
        t.step(tick_at_us(100));

        let tick = tick_at_us(200);
        let armed_d = t.debug_read(tick, REG_ARMED);
        let intr_d = t.debug_read(tick, REG_INTR);
        let ints_d = t.debug_read(tick, REG_INTS);
        // No side effects — calling again must produce the same values.
        assert_eq!(t.debug_read(tick, REG_ARMED), armed_d);
        assert_eq!(t.debug_read(tick, REG_INTR), intr_d);
        assert_eq!(t.debug_read(tick, REG_INTS), ints_d);
        // debug_read of TIMELR must not change the latched high.
        let high_before = t.latched_high;
        let _ = t.debug_read(tick_at_us(0x1_0000_0000), REG_TIMELR);
        assert_eq!(t.latched_high, high_before);
    }

    #[test]
    fn dbgpause_and_pause_are_no_ops() {
        let mut t = Timer::new();
        t.write(Tick(0), REG_DBGPAUSE, 0xFFFF_FFFF);
        t.write(Tick(0), REG_PAUSE, 0xFFFF_FFFF);
        // Counter must still advance.
        assert_eq!(t.read(tick_at_us(123), REG_TIMERAWL), 123);
    }

    /// Regression: an alarm whose target lives on the "other side" of a 32-bit
    /// counter-low wrap must not fire immediately just because `target` is
    /// numerically less than `current_low`. The match is a 32-bit wrap-modulo
    /// compare relative to the counter value when the alarm was armed.
    #[test]
    fn alarm_uses_32bit_wrap_modulo_match() {
        let mut t = Timer::new();
        // Advance the counter to ~0xFFFF_FFF0 by injecting an offset via TIMELW.
        // The 64-bit pair (high=0, low=0xFFFF_FFF0) — needs both writes because
        // TIMEHW is staged.
        t.write(Tick(0), REG_TIMEHW, 0);
        t.write(Tick(0), REG_TIMELW, 0xFFFF_FFF0);
        assert_eq!(t.read(Tick(0), REG_TIMERAWL), 0xFFFF_FFF0);

        // Arm alarm0 at 0x10 — that's "wrap and then 0x10us later", i.e. 0x20us
        // in the future, NOT immediate.
        t.write(Tick(0), REG_ALARM0, 0x10);
        t.write(Tick(0), REG_INTE, 1);

        // Immediate step must not fire — alarm has not yet been reached.
        assert_eq!(t.step(Tick(0)), 0);
        assert_eq!(t.read(Tick(0), REG_ARMED) & 1, 1);

        // Advance virtual time by 0x1F us — still before wrap+0x10. No fire.
        assert_eq!(t.step(tick_at_us(0x1F)), 0);
        assert_eq!(t.read(tick_at_us(0x1F), REG_ARMED) & 1, 1);

        // Advance to wrap point + 0x10 us total => fires.
        assert_eq!(t.step(tick_at_us(0x20)), 1);
        assert_eq!(t.read(tick_at_us(0x20), REG_ARMED) & 1, 0);
        assert_eq!(t.read(tick_at_us(0x20), REG_INTR) & 1, 1);
    }

    /// next_due must also use wrap-modulo arithmetic for the same reason.
    #[test]
    fn next_due_uses_wrap_modulo_match() {
        let mut t = Timer::new();
        t.write(Tick(0), REG_TIMEHW, 0);
        t.write(Tick(0), REG_TIMELW, 0xFFFF_FFF0);
        let now = Tick(0);
        t.write(now, REG_ALARM0, 0x10);

        // Should be 0x20 us in the future, not "immediately past-due".
        let due = t.next_due(now).expect("alarm armed");
        assert_eq!(due, tick_at_us(0x20));
    }

    /// Regression: TIMEHW is a *staged* write — TIMEHR/LR/RAWH/RAWL must keep
    /// observing the previous counter until the next TIMELW commits the pair.
    #[test]
    fn timehw_is_staged_until_timelw_commits() {
        let mut t = Timer::new();
        // Start from a known counter value: high=0x1, low=0x1000.
        t.write(Tick(0), REG_TIMEHW, 0x1);
        t.write(Tick(0), REG_TIMELW, 0x1000);
        assert_eq!(t.read(Tick(0), REG_TIMERAWH), 0x1);
        assert_eq!(t.read(Tick(0), REG_TIMERAWL), 0x1000);

        // Now stage a NEW high half. Until TIMELW commits, no register may
        // expose the new high — TIMEHR/RAWH must still report 0x1.
        t.write(Tick(0), REG_TIMEHW, 0xCAFE);
        assert_eq!(t.read(Tick(0), REG_TIMERAWH), 0x1);
        assert_eq!(t.read(Tick(0), REG_TIMERAWL), 0x1000);

        // TIMELR latches the live high half; with TIMEHW still pending the
        // latched value must be the old high (0x1), not 0xCAFE.
        let _ = t.read(Tick(0), REG_TIMELR);
        assert_eq!(t.read(Tick(0), REG_TIMEHR), 0x1);

        // Now commit with TIMELW.
        t.write(Tick(0), REG_TIMELW, 0x2000);
        assert_eq!(t.read(Tick(0), REG_TIMERAWH), 0xCAFE);
        assert_eq!(t.read(Tick(0), REG_TIMERAWL), 0x2000);
    }

    /// Regression: a lone TIMELW (no preceding TIMEHW) must modify only the
    /// low half — the current high half must survive.
    #[test]
    fn timelw_alone_preserves_high_half() {
        let mut t = Timer::new();
        // Prime: high=0x42, low=0x100.
        t.write(Tick(0), REG_TIMEHW, 0x42);
        t.write(Tick(0), REG_TIMELW, 0x100);
        assert_eq!(t.read(Tick(0), REG_TIMERAWH), 0x42);

        // Lone TIMELW.
        t.write(Tick(0), REG_TIMELW, 0x9999);
        assert_eq!(t.read(Tick(0), REG_TIMERAWH), 0x42);
        assert_eq!(t.read(Tick(0), REG_TIMERAWL), 0x9999);
    }

    /// Regression: INTR is W1C — the APB CLR alias must actually clear the
    /// requested bit. A naive generic RMW (`read; current & !value; write`)
    /// would feed `current & !value` through W1C, which clears the *other*
    /// bits and leaves the requested bit set. `alias_write` short-circuits
    /// this by treating any alias write to INTR as a direct W1C.
    #[test]
    fn intr_alias_clr_clears_the_requested_bit() {
        let mut t = Timer::new();
        // Raise raw_ints[0] via a real alarm fire.
        t.write(Tick(0), REG_ALARM0, 100);
        t.step(tick_at_us(100));
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 1);

        // CLR-alias write of bit 0 must clear bit 0.
        assert!(t.alias_write(Tick(0), REG_INTR, WriteKind::Clr, 0x1));
        assert_eq!(t.read(Tick(0), REG_INTR) & 1, 0);
    }

    /// All alias kinds on INTR collapse to W1C-of-the-value; verify SET and
    /// XOR behave the same as CLR (clear the requested bit).
    #[test]
    fn intr_alias_set_and_xor_also_clear_the_requested_bit() {
        for kind in [WriteKind::Set, WriteKind::Xor] {
            let mut t = Timer::new();
            t.write(Tick(0), REG_ALARM0, 100);
            t.step(tick_at_us(100));
            assert_eq!(t.read(Tick(0), REG_INTR) & 1, 1, "kind={kind:?}");
            assert!(t.alias_write(Tick(0), REG_INTR, kind, 0x1));
            assert_eq!(t.read(Tick(0), REG_INTR) & 1, 0, "kind={kind:?}");
        }
    }

    /// alias_write must return false for non-INTR registers so the caller
    /// falls back to the generic RMW path.
    #[test]
    fn alias_write_only_handles_intr() {
        let mut t = Timer::new();
        assert!(!t.alias_write(Tick(0), REG_ALARM0, WriteKind::Set, 0xFF));
        assert!(!t.alias_write(Tick(0), REG_INTE, WriteKind::Set, 0xFF));
        assert!(!t.alias_write(Tick(0), REG_ARMED, WriteKind::Clr, 0xFF));
    }

    /// Regression: pin RP2350 TIMER register offsets to the values declared in
    /// the official pico-sdk header
    /// `pico-sdk/src/rp2350/hardware_regs/include/hardware/regs/timer.h`.
    ///
    /// On RP2040 the interrupt block (INTR/INTE/INTF/INTS) sits at
    /// 0x34/0x38/0x3C/0x40 with no LOCKED/SOURCE registers. On RP2350 two new
    /// control registers — LOCKED and SOURCE — were inserted *before* the
    /// interrupt block at 0x34/0x38, shifting INTR/INTE/INTF/INTS by +8 bytes
    /// to 0x3C/0x40/0x44/0x48. A previous implementation accidentally kept
    /// the RP2040 layout and appended LOCKED/SOURCE at 0x44/0x48, which was
    /// silicon-incompatible. This test prevents that regression.
    #[test]
    fn register_offsets_match_rp2350_datasheet() {
        // The full RP2350 TIMER block layout (datasheet §12.8 / pico-sdk
        // hardware/regs/timer.h):
        assert_eq!(REG_TIMEHW, 0x00);
        assert_eq!(REG_TIMELW, 0x04);
        assert_eq!(REG_TIMEHR, 0x08);
        assert_eq!(REG_TIMELR, 0x0C);
        assert_eq!(REG_ALARM0, 0x10);
        assert_eq!(REG_ALARM3, 0x1C);
        assert_eq!(REG_ARMED, 0x20);
        assert_eq!(REG_TIMERAWH, 0x24);
        assert_eq!(REG_TIMERAWL, 0x28);
        assert_eq!(REG_DBGPAUSE, 0x2C);
        assert_eq!(REG_PAUSE, 0x30);
        // RP2350-specific control registers (NOT present on RP2040), inserted
        // before the interrupt block:
        assert_eq!(REG_LOCKED, 0x34);
        assert_eq!(REG_SOURCE, 0x38);
        // Interrupt block — shifted by +8 vs RP2040:
        assert_eq!(REG_INTR, 0x3C);
        assert_eq!(REG_INTE, 0x40);
        assert_eq!(REG_INTF, 0x44);
        assert_eq!(REG_INTS, 0x48);
    }
}
