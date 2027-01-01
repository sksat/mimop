//! ARMv6-M SysTick (B3.3), evaluated lazily in virtual processor-clock ticks.
//! The SoC supplies the external-reference period, virtual time and deadlines,
//! debug-halt calls, and the SYST_CALIB value exposed through the SCS.

use mimop::derived_clock::DerivedClock;

/// ARMv6-M B3.3 SysTick control/status register offset.
pub const SYST_CSR: u32 = 0x010;
/// ARMv6-M B3.3 SysTick reload register offset.
pub const SYST_RVR: u32 = 0x014;
/// ARMv6-M B3.3 SysTick current-value register offset.
pub const SYST_CVR: u32 = 0x018;
/// ARMv6-M B3.3 SysTick calibration register offset.
pub const SYST_CALIB: u32 = 0x01C;

/// ARMv6-M B3.3 SysTick CSR bit positions.
pub mod csr {
    /// Enable counter clocking.
    pub const ENABLE: u32 = 1 << 0;
    /// Pend SysTick on a 1-to-0 counter transition.
    pub const TICKINT: u32 = 1 << 1;
    /// Select processor clock instead of SoC reference clock.
    pub const CLKSOURCE: u32 = 1 << 2;
    /// Sticky counter transition flag, cleared by CSR read.
    pub const COUNTFLAG: u32 = 1 << 16;
}

/// Default calibration for direct timer peeks; the SCS uses the SoC value.
pub const SYST_CALIB_VALUE: u32 = 0x0000_0000;

/// 24-bit counter / reload mask.
pub const COUNTER_MASK: u32 = 0x00FF_FFFF;

/// `next_fire` value when the counter cannot reach a 1 → 0 transition.
pub const NEVER: u64 = u64::MAX;

/// The external reference clock, seen from the processor clock.
pub trait Reference: Clone {
    /// Takes the edges in the tick interval `(from, to]`. Intervals follow each other.
    fn take_edges(&mut self, from: u64, to: u64) -> u64;
    /// Drops the edges up to `tick`.
    fn skip_to(&mut self, _tick: u64) {}
    /// Tick of the `k`-th edge (`k >= 1`) after the last interval, which ended at `tick`.
    fn nth_edge(&self, tick: u64, k: u64) -> u64;
    /// The clock stands still for `ticks` from `start` on.
    fn defer(&mut self, _start: u64, _ticks: u64) {}
    /// Rejects a malformed saved clock before its first use.
    fn valid(&self) -> bool;
}

/// A reference clock with one edge in a fixed number of processor ticks.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Divided(u64);

impl From<u64> for Divided {
    fn from(ticks: u64) -> Self {
        Self(ticks.max(1))
    }
}

impl Reference for Divided {
    fn take_edges(&mut self, from: u64, to: u64) -> u64 {
        to / self.0 - from / self.0
    }
    fn nth_edge(&self, tick: u64, k: u64) -> u64 {
        (tick / self.0).saturating_add(k).saturating_mul(self.0)
    }
    fn valid(&self) -> bool {
        self.0 != 0
    }
}

/// A reference clock from a tick generator that can change its rate or stop.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Generated {
    clock: DerivedClock,
    seen: u64,
}

impl From<DerivedClock> for Generated {
    fn from(clock: DerivedClock) -> Self {
        Self { clock, seen: 0 }
    }
}

impl Reference for Generated {
    fn take_edges(&mut self, _from: u64, to: u64) -> u64 {
        let count = self.clock.at(to);
        count - std::mem::replace(&mut self.seen, count)
    }
    fn skip_to(&mut self, tick: u64) {
        self.seen = self.clock.at(tick);
    }
    fn nth_edge(&self, _tick: u64, k: u64) -> u64 {
        self.clock.tick_of(self.seen.saturating_add(k))
    }
    fn defer(&mut self, start: u64, ticks: u64) {
        self.clock.defer(start, ticks);
    }
    fn valid(&self) -> bool {
        self.clock.valid()
    }
}

/// One core's 24-bit SysTick counter (ARMv6-M B3.3).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SysTick<R = Divided> {
    enable: bool,
    tickint: bool,
    clksource: bool,
    rvr: u32,
    countflag: bool,
    /// Counter value at tick `base`.
    value: u32,
    base: u64,
    /// Tick of the next 1 → 0 transition ([`NEVER`] if none).
    next_fire: u64,
    reference: R,
    paused: bool,
}

impl<R> SysTick<R> {
    /// Creates a counter with the SoC's reference clock.
    pub fn new(reference: impl Into<R>) -> Self {
        Self {
            enable: false,
            tickint: false,
            clksource: false,
            rvr: 0,
            countflag: false,
            value: 0,
            base: 0,
            next_fire: NEVER,
            reference: reference.into(),
            paused: false,
        }
    }
}

/// Counter value and number of 1 → 0 transitions after `k` clock edges
/// starting from `v` with reload value `rvr`.
fn value_after(v: u32, rvr: u32, k: u64) -> (u32, u64) {
    if k == 0 {
        return (v, 0);
    }
    if v > 0 && k <= v as u64 {
        return (v - k as u32, u64::from(k == v as u64));
    }
    // The counter sits at 0 after `v` edges (one 1 → 0 transition when it
    // started above 0); `r` edges remain from there.
    let (events, r) = if v > 0 { (1, k - v as u64) } else { (0, k) };
    if r == 0 || rvr == 0 {
        return (0, events);
    }
    let period = rvr as u64 + 1;
    // Edge 1 reloads RVR, edge `period` reaches 0 again.
    let pos = (r - 1) % period;
    (rvr - pos as u32, events + r / period)
}

impl<R: Reference> SysTick<R> {
    /// Every clock stands still for `n` ticks from `start` on.
    pub fn defer(&mut self, start: u64, n: u64) {
        self.reference.defer(start, n);
        self.base = self.base.saturating_add(n);
        self.recompute_next_fire();
    }
    /// Only the reference clock stands still for `n` ticks from `start` on.
    pub fn defer_reference(&mut self, start: u64, n: u64) {
        self.reference.defer(start, n);
        self.recompute_next_fire();
    }
    /// Deadline while the reference clock may stand still.
    pub fn running_due(&self, reference_stopped: bool) -> u64 {
        if reference_stopped && !self.clksource {
            NEVER
        } else {
            self.next_fire
        }
    }
    /// Reject malformed persisted counter geometry before deadline arithmetic.
    pub fn valid_saved_state(&self, now: u64) -> bool {
        self.reference.valid()
            && self.rvr <= COUNTER_MASK
            && self.value <= COUNTER_MASK
            && self.base <= now
            && (self.next_fire == NEVER || self.next_fire >= self.base)
    }
    /// Tick of the next 1 → 0 transition ([`NEVER`] when disabled or
    /// unable to fire).
    pub fn next_fire(&self) -> u64 {
        self.next_fire
    }

    /// Clock edges in the tick interval `(from, to]`.
    fn clocks(&mut self, from: u64, to: u64) -> u64 {
        if self.clksource {
            self.reference.skip_to(to);
            to - from
        } else {
            self.reference.take_edges(from, to)
        }
    }

    /// Tick of the `k`-th clock edge after `base` (`k >= 1`).
    fn tick_of_edge(&self, base: u64, k: u64) -> u64 {
        if self.clksource {
            base.saturating_add(k)
        } else {
            self.reference.nth_edge(base, k)
        }
    }

    /// Continues from `now` without the edges up to there.
    fn rebase(&mut self, now: u64) {
        self.base = now;
        self.reference.skip_to(now);
    }

    fn recompute_next_fire(&mut self) {
        self.next_fire = if !self.enable || self.paused {
            NEVER
        } else if self.value > 0 {
            self.tick_of_edge(self.base, self.value as u64)
        } else if self.rvr == 0 {
            NEVER
        } else {
            self.tick_of_edge(self.base, self.rvr as u64 + 1)
        };
    }

    /// Advance the counter to tick `now`. Returns the number of 1 → 0
    /// transitions (COUNTFLAG is set when non-zero); the caller pends the
    /// SysTick exception when [`Self::tickint`] is set.
    pub fn advance(&mut self, now: u64) -> u64 {
        if now <= self.base {
            return 0;
        }
        let k = if self.enable && !self.paused {
            self.clocks(self.base, now)
        } else {
            self.reference.skip_to(now);
            0
        };
        let (value, events) = value_after(self.value, self.rvr, k);
        self.value = value;
        self.base = now;
        if events > 0 {
            self.countflag = true;
        }
        self.recompute_next_fire();
        events
    }

    /// Freeze counter while its core is debug-halted.
    pub fn pause(&mut self, now: u64) {
        if self.paused {
            return;
        }
        self.advance(now.saturating_sub(1));
        self.rebase(now);
        self.paused = true;
        self.recompute_next_fire();
    }

    /// Resume counter at `now` without counting halted time.
    pub fn resume(&mut self, now: u64) {
        if !self.paused {
            return;
        }
        self.rebase(now);
        self.paused = false;
        self.recompute_next_fire();
    }

    /// Whether a transition should pend the SysTick exception.
    pub fn tickint(&self) -> bool {
        self.tickint
    }

    fn csr_value(&self) -> u32 {
        let mut v = 0;
        if self.enable {
            v |= csr::ENABLE;
        }
        if self.tickint {
            v |= csr::TICKINT;
        }
        if self.clksource {
            v |= csr::CLKSOURCE;
        }
        if self.countflag {
            v |= csr::COUNTFLAG;
        }
        v
    }

    /// Side-effect-free view of register `offset` as of the last advance
    /// (debugger / probe paths).
    pub fn peek(&self, offset: u32) -> u32 {
        match offset {
            SYST_CSR => self.csr_value(),
            SYST_RVR => self.rvr,
            SYST_CVR => self.value,
            SYST_CALIB => SYST_CALIB_VALUE,
            _ => 0,
        }
    }

    /// Side-effect-free view of the timer as of tick `now`: a copy advanced
    /// to `now` (counter value and COUNTFLAG exact, unlike [`Self::peek`]
    /// on the live state, which shows the last lazy advance). Returns the
    /// copy and whether a 1 -> 0 transition happened since that advance.
    pub fn view_at(&self, now: u64) -> (Self, bool) {
        let mut copy = self.clone();
        let events = copy.advance(now);
        (copy, events > 0)
    }

    /// Software read at tick `now` (the caller has already called
    /// [`Self::advance`]). Reading SYST_CSR clears COUNTFLAG.
    pub fn read(&mut self, offset: u32) -> u32 {
        let v = self.peek(offset);
        if offset == SYST_CSR {
            self.countflag = false;
        }
        v
    }

    /// Apply a PPB write before the clock edge of `now` (ARMv6-M B3.3).
    /// A CVR write on a due tick cancels that tick's pending transition.
    pub fn write_on_tick(&mut self, offset: u32, value: u32, now: u64) {
        self.advance(now.saturating_sub(1));
        if offset == SYST_CVR {
            self.rebase(now);
        }
        self.write(offset, value);
    }

    /// Software write (the caller has already called [`Self::advance`]
    /// to the write's tick).
    pub fn write(&mut self, offset: u32, value: u32) {
        match offset {
            SYST_CSR => {
                self.enable = value & csr::ENABLE != 0;
                self.tickint = value & csr::TICKINT != 0;
                self.clksource = value & csr::CLKSOURCE != 0;
            }
            SYST_RVR => self.rvr = value & COUNTER_MASK,
            SYST_CVR => {
                self.value = 0;
                self.countflag = false;
            }
            _ => {}
        }
        self.recompute_next_fire();
    }
}

impl SysTick<Generated> {
    /// The tick generator changed its rate or phase. Its count stays continuous.
    pub fn set_generator(&mut self, clock: &DerivedClock) {
        self.reference.clock.clone_from(clock);
        self.recompute_next_fire();
    }
}

#[cfg(test)]
mod saved_state_tests {
    use super::*;

    #[test]
    fn the_reference_changes_its_rate_while_counting() {
        let mut clock = DerivedClock::new(125, 1);
        let mut s = SysTick::<Generated>::new(clock.clone());
        s.write(SYST_RVR, 9);
        s.write_on_tick(SYST_CSR, csr::ENABLE, 1000);
        assert_eq!(s.next_fire(), 1000 + 9 * 125);
        // 250 MHz from the middle of an interval on, without a sample in between.
        clock.set_ratio(1187, 250, 1);
        s.set_generator(&clock);
        assert_eq!(s.next_fire(), 1187 + 126 + 7 * 250);
        clock.defer(1200, 50);
        s.defer(1200, 50);
        assert_eq!(s.next_fire(), 1187 + 126 + 7 * 250 + 50);
        let due = s.next_fire();
        assert_eq!((s.advance(due - 1), s.advance(due)), (0, 1));
    }

    #[test]
    fn invalid_reference_period_is_rejected() {
        let mut systick = SysTick::<Divided>::new(8);
        assert!(systick.valid_saved_state(0));
        systick.reference = Divided(0);
        assert!(!systick.valid_saved_state(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_after_matches_a_step_by_step_model() {
        for rvr in [0u32, 1, 2, 5] {
            for v0 in [0u32, 1, 3, 7] {
                let (mut v, mut ev) = (v0, 0u64);
                for k in 1..40u64 {
                    // one edge of the reference model
                    if v == 0 {
                        v = rvr;
                    } else {
                        v -= 1;
                        if v == 0 {
                            ev += 1;
                        }
                    }
                    assert_eq!(value_after(v0, rvr, k), (v, ev), "v0={v0} rvr={rvr} k={k}");
                }
            }
        }
    }
}
