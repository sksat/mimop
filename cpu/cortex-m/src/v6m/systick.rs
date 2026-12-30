//! ARMv6-M SysTick (B3.3), evaluated lazily in virtual processor-clock ticks.
//! The SoC supplies the external-reference period, virtual time and deadlines,
//! debug-halt calls, and the SYST_CALIB value exposed through the SCS.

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

/// One core's 24-bit SysTick counter (ARMv6-M B3.3).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SysTick {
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
    reference_ticks: u64,
    paused: bool,
}

impl Default for SysTick {
    fn default() -> Self {
        Self {
            enable: false,
            tickint: false,
            clksource: false,
            rvr: 0,
            countflag: false,
            value: 0,
            base: 0,
            next_fire: NEVER,
            reference_ticks: 1,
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

impl SysTick {
    pub fn defer(&mut self, n: u64) {
        self.base = self.base.saturating_add(n);
        self.next_fire = self.next_fire.saturating_add(n);
    }
    /// Reject malformed persisted counter geometry before deadline arithmetic.
    pub fn valid_saved_state(&self, now: u64) -> bool {
        self.reference_ticks != 0
            && self.rvr <= COUNTER_MASK
            && self.value <= COUNTER_MASK
            && self.base <= now
            && (self.next_fire == NEVER || self.next_fire >= self.base)
    }
    /// Create a counter with a SoC-supplied reference period in processor ticks.
    pub fn new(reference_ticks: u64) -> Self {
        Self {
            reference_ticks: reference_ticks.max(1),
            ..Self::default()
        }
    }

    /// Tick of the next 1 → 0 transition ([`NEVER`] when disabled or
    /// unable to fire).
    pub fn next_fire(&self) -> u64 {
        self.next_fire
    }

    /// Clock edges in the tick interval `(from, to]`.
    fn clocks(&self, from: u64, to: u64) -> u64 {
        if self.clksource {
            to - from
        } else {
            to / self.reference_ticks - from / self.reference_ticks
        }
    }

    /// Tick of the `k`-th clock edge after `base` (`k >= 1`).
    fn tick_of_edge(&self, base: u64, k: u64) -> u64 {
        if self.clksource {
            base.saturating_add(k)
        } else {
            (base / self.reference_ticks)
                .saturating_add(k)
                .saturating_mul(self.reference_ticks)
        }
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
        self.base = now;
        self.paused = true;
        self.recompute_next_fire();
    }

    /// Resume counter at `now` without counting halted time.
    pub fn resume(&mut self, now: u64) {
        if !self.paused {
            return;
        }
        self.base = now;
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
    pub fn view_at(&self, now: u64) -> (SysTick, bool) {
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
            self.base = now;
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

#[cfg(test)]
mod saved_state_tests {
    use super::*;

    #[test]
    fn invalid_reference_period_is_rejected() {
        let mut systick = SysTick::new(8);
        assert!(systick.valid_saved_state(0));
        systick.reference_ticks = 0;
        assert!(!systick.valid_saved_state(0));
    }
}
