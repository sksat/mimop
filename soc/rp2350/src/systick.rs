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
//! `CLKSOURCE = 0` counts the ticks of the core's generator in the TICKS block (§8.5),
//! `CLKSOURCE = 1` the cycles of clk_sys.

use mimop::derived_clock::DerivedClock;
use mimop_cortex_m::v6m::systick::Generated;
pub use mimop_cortex_m::v6m::systick::{
    COUNTER_MASK, NEVER, SYST_CALIB, SYST_CALIB_VALUE, SYST_CSR, SYST_CVR, SYST_RVR, csr,
};

/// One core's SysTick.
pub type SysTick = mimop_cortex_m::v6m::systick::SysTick<Generated>;

/// A SysTick whose generator gives a tick each microsecond at the nominal clk_sys.
pub fn new() -> SysTick {
    SysTick::new(DerivedClock::new(crate::timer::SYS_CLK_HZ / 1_000_000, 1))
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
        let mut st = new();
        assert_eq!(r(&mut st, 0, SYST_CSR), 0);
        assert_eq!(r(&mut st, 0, SYST_RVR), 0);
        assert_eq!(r(&mut st, 0, SYST_CVR), 0);
        assert_eq!(r(&mut st, 0, SYST_CALIB), SYST_CALIB_VALUE);
        assert_eq!(st.next_fire(), NEVER);
    }

    #[test]
    fn processor_clock_period_is_reload_plus_one() {
        let mut st = new();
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
        let mut st = new();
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
        let mut st = new();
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
        let mut st = new();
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
        let mut st = new();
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
        let mut st = new();
        w(&mut st, 0, SYST_RVR, 4);
        w(&mut st, 0, SYST_CSR, csr::ENABLE | csr::CLKSOURCE);
        // tick 1: 4, tick 3: 2
        w(&mut st, 3, SYST_RVR, 9);
        assert_eq!(st.next_fire(), 5, "current count keeps going");
        st.advance(5);
        assert_eq!(st.next_fire(), 15, "new period 10");
    }
}
