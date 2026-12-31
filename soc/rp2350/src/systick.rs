//! Cortex-M33 SysTick timer, one per core, at
//! `0xE000_E010..0xE000_E01F` inside the SCS window (owned by [`crate::scs::Scs`]).
//!
//! 24-bit down counter (ARMv8-M B11.1, RP2350 datasheet §3.7.5 SYST_*):
//!
//! - while `SYST_CSR.ENABLE` is set the counter decrements on every
//!   SysTick clock edge; from 0 it reloads `SYST_RVR` on the next edge.
//!   The 1 → 0 transition sets `COUNTFLAG` and, with `TICKINT`, pends the
//!   SysTick exception. A reload value of 0 therefore never fires.
//! - `COUNTFLAG` clears when `SYST_CSR` is read by software and when
//!   `SYST_CVR` is written. Any write to `SYST_CVR` clears the counter to 0.
//!   Debugger / probe peeks ([`SysTick::peek`], `Scs::read`) are
//!   side-effect free and do not clear it. This follows the ARMv8-M ARM
//!   (a debugger read does not change COUNTFLAG) and keeps observation
//!   from perturbing the run; the RP2350 register table (Table 189) says
//!   "Clears on read by application or debugger" — a deliberate deviation
//!   until HIL shows otherwise. Peeks also show the state as of the last
//!   lazy advance, so SYST_CVR / COUNTFLAG may be stale by up to a period.
//! - `SYST_CALIB` reads as `0x0000_0000` per the register table (Table 192:
//!   NOREF = 0, SKEW = 0, TENMS = 0). The datasheet prose (§8.5.1) mentions
//!   a hardwired 100,000 — the table's reset value is used (HIL-unverified;
//!   switch [`SYST_CALIB_VALUE`] if silicon reads TENMS = 100,000 — CMSIS
//!   code scaling from TENMS gets a reload of 0 here, which never fires).
//!
//! Clock sources, in the virtual-time model (1 [`mimop::time::Tick`]
//! = one `clk_sys` cycle):
//!
//! - `CLKSOURCE = 1` (processor clock): one count per tick.
//! - `CLKSOURCE = 0` (external reference): RP2350 feeds each core's SysTick
//!   from the TICKS block (proc0 / proc1 tick generators, §8.5). The TICKS
//!   block is not modelled; like TIMER0/1 (`crate::timer`) the reference is
//!   a fixed 1 µs timebase — one count on every tick that is a multiple of
//!   [`REF_TICKS_PER_COUNT`] (`SYS_CLK_HZ / 1 MHz` = 150).
//!
//! The counter is evaluated lazily: the state is `(value, base)` = counter
//! value at tick `base`, advanced on every register access and when the
//! system reaches [`SysTick::next_fire`] (a single compare per core per
//! tick in `Rp2350System::step_one`). Everything is a pure function of
//! virtual time, so runs are deterministic.

use crate::timer::SYS_CLK_HZ;

/// SCS offsets (relative to 0xE000_E000).
pub const SYST_CSR: u32 = 0x010;
pub const SYST_RVR: u32 = 0x014;
pub const SYST_CVR: u32 = 0x018;
pub const SYST_CALIB: u32 = 0x01C;

/// SYST_CSR bits.
pub mod csr {
    pub const ENABLE: u32 = 1 << 0;
    pub const TICKINT: u32 = 1 << 1;
    pub const CLKSOURCE: u32 = 1 << 2;
    pub const COUNTFLAG: u32 = 1 << 16;
}

/// SYST_CALIB read value (Table 192 reset values).
pub const SYST_CALIB_VALUE: u32 = 0x0000_0000;

/// 24-bit counter / reload mask.
pub const COUNTER_MASK: u32 = 0x00FF_FFFF;

/// Ticks per external-reference count (1 µs timebase, see module docs).
pub const REF_TICKS_PER_COUNT: u64 = SYS_CLK_HZ / 1_000_000;

/// `next_fire` value when the counter cannot reach a 1 → 0 transition.
pub const NEVER: u64 = u64::MAX;

/// One core's SysTick.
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
    pub(crate) fn running_due(&self, reference_stopped: bool) -> u64 {
        if reference_stopped && !self.clksource {
            NEVER
        } else {
            self.next_fire
        }
    }
    pub(crate) fn defer_reference(&mut self, n: u64) {
        if !self.clksource {
            self.defer(n);
        }
    }
    pub fn defer(&mut self, n: u64) {
        self.base = self.base.saturating_add(n);
        self.next_fire = self.next_fire.saturating_add(n);
    }
    pub fn new() -> Self {
        Self::default()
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
            to / REF_TICKS_PER_COUNT - from / REF_TICKS_PER_COUNT
        }
    }

    /// Tick of the `k`-th clock edge after `base` (`k >= 1`).
    fn tick_of_edge(&self, base: u64, k: u64) -> u64 {
        if self.clksource {
            base.saturating_add(k)
        } else {
            (base / REF_TICKS_PER_COUNT)
                .saturating_add(k)
                .saturating_mul(REF_TICKS_PER_COUNT)
        }
    }

    fn recompute_next_fire(&mut self) {
        self.next_fire = if !self.enable {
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
        let k = if self.enable {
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
mod tests {
    use super::*;

    /// Write at tick `t` (advance first, like `Scs`).
    fn w(st: &mut SysTick, t: u64, off: u32, v: u32) {
        st.advance(t);
        st.write(off, v);
    }

    fn r(st: &mut SysTick, t: u64, off: u32) -> u32 {
        st.advance(t);
        st.read(off)
    }

    #[test]
    fn reset_state() {
        let mut st = SysTick::new();
        assert_eq!(r(&mut st, 0, SYST_CSR), 0);
        assert_eq!(r(&mut st, 0, SYST_RVR), 0);
        assert_eq!(r(&mut st, 0, SYST_CVR), 0);
        assert_eq!(r(&mut st, 0, SYST_CALIB), SYST_CALIB_VALUE);
        assert_eq!(st.next_fire(), NEVER);
    }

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

    #[test]
    fn processor_clock_period_is_reload_plus_one() {
        let mut st = SysTick::new();
        w(&mut st, 100, SYST_RVR, 9);
        w(&mut st, 100, SYST_CVR, 0);
        w(
            &mut st,
            100,
            SYST_CSR,
            csr::ENABLE | csr::TICKINT | csr::CLKSOURCE,
        );
        // tick 101: reload to 9; tick 110: 1 -> 0.
        assert_eq!(st.next_fire(), 110);
        assert_eq!(r(&mut st, 101, SYST_CVR), 9);
        assert_eq!(r(&mut st, 105, SYST_CVR), 5);
        assert_eq!(r(&mut st, 109, SYST_CSR) & csr::COUNTFLAG, 0);
        assert_eq!(st.advance(110), 1);
        assert_eq!(st.next_fire(), 120);
        assert_eq!(r(&mut st, 110, SYST_CVR), 0);
        assert_eq!(r(&mut st, 111, SYST_CVR), 9);
        assert_eq!(st.advance(139), 2, "fires at 120 and 130");
        assert_eq!(st.next_fire(), 140);
    }

    #[test]
    fn countflag_clears_on_csr_read_and_cvr_write() {
        let mut st = SysTick::new();
        w(&mut st, 0, SYST_RVR, 3);
        w(&mut st, 0, SYST_CSR, csr::ENABLE | csr::CLKSOURCE);
        let v = r(&mut st, 10, SYST_CSR);
        assert_ne!(v & csr::COUNTFLAG, 0);
        assert_eq!(v & 0x7, csr::ENABLE | csr::CLKSOURCE);
        assert_eq!(
            r(&mut st, 10, SYST_CSR) & csr::COUNTFLAG,
            0,
            "clear on read"
        );
        // peek does not clear
        st.advance(20);
        assert_ne!(st.peek(SYST_CSR) & csr::COUNTFLAG, 0);
        assert_ne!(st.peek(SYST_CSR) & csr::COUNTFLAG, 0);
        // CVR write clears COUNTFLAG and the counter
        w(&mut st, 21, SYST_CVR, 0xDEAD);
        assert_eq!(st.peek(SYST_CSR) & csr::COUNTFLAG, 0);
        assert_eq!(st.peek(SYST_CVR), 0);
        assert_eq!(r(&mut st, 22, SYST_CVR), 3, "reload on the next edge");
    }

    #[test]
    fn reload_zero_never_fires() {
        let mut st = SysTick::new();
        w(
            &mut st,
            0,
            SYST_CSR,
            csr::ENABLE | csr::TICKINT | csr::CLKSOURCE,
        );
        assert_eq!(st.next_fire(), NEVER);
        assert_eq!(st.advance(1000), 0);
        assert_eq!(r(&mut st, 1000, SYST_CVR), 0);
    }

    #[test]
    fn rvr_is_24_bits_and_counter_stops_when_disabled() {
        let mut st = SysTick::new();
        w(&mut st, 0, SYST_RVR, 0xFFFF_FFFF);
        assert_eq!(st.peek(SYST_RVR), COUNTER_MASK);
        w(&mut st, 0, SYST_CSR, csr::ENABLE | csr::CLKSOURCE);
        assert_eq!(r(&mut st, 5, SYST_CVR), COUNTER_MASK - 4);
        w(&mut st, 5, SYST_CSR, csr::CLKSOURCE);
        assert_eq!(r(&mut st, 500, SYST_CVR), COUNTER_MASK - 4, "frozen");
        assert_eq!(st.next_fire(), NEVER);
        w(&mut st, 500, SYST_CSR, csr::ENABLE | csr::CLKSOURCE);
        assert_eq!(r(&mut st, 502, SYST_CVR), COUNTER_MASK - 6, "resumes");
    }

    #[test]
    fn external_reference_counts_once_per_microsecond() {
        let mut st = SysTick::new();
        w(&mut st, 10, SYST_RVR, 1);
        w(&mut st, 10, SYST_CSR, csr::ENABLE | csr::TICKINT);
        // Edges at 150 (reload -> 1), 300 (1 -> 0), 450 (reload), 600 ...
        assert_eq!(st.next_fire(), 300);
        assert_eq!(r(&mut st, 149, SYST_CVR), 0);
        assert_eq!(r(&mut st, 150, SYST_CVR), 1);
        assert_eq!(st.advance(300), 1);
        assert_eq!(st.next_fire(), 600);
        assert_eq!(st.advance(1200), 3, "600, 900, 1200");
    }

    #[test]
    fn rvr_change_applies_at_the_next_reload() {
        let mut st = SysTick::new();
        w(&mut st, 0, SYST_RVR, 4);
        w(&mut st, 0, SYST_CSR, csr::ENABLE | csr::CLKSOURCE);
        // tick 1: 4, tick 3: 2
        w(&mut st, 3, SYST_RVR, 9);
        assert_eq!(st.next_fire(), 5, "current count keeps going");
        st.advance(5);
        assert_eq!(st.next_fire(), 15, "new period 10");
    }
}
