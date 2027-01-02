//! ATmega328P Watchdog Timer (WDT).
//!
//! Register addresses (data memory):
//!   MCUSR  = 0x54 (MCU Status Register: WDRF, BORF, EXTRF, PORF reset flags)
//!   WDTCSR = 0x60 (Watchdog Timer Control/Status Register)
//!
//! WDTCSR bit layout:
//!   bit 7 — WDIF : Watchdog interrupt flag (write-1-to-clear, cleared on ISR entry)
//!   bit 6 — WDIE : Watchdog interrupt enable
//!   bit 5 — WDP3 : Prescaler bit 3
//!   bit 4 — WDCE : Watchdog change enable (timed sequence)
//!   bit 3 — WDE  : Watchdog system reset enable
//!   bit 2 — WDP2 : Prescaler bit 2
//!   bit 1 — WDP1 : Prescaler bit 1
//!   bit 0 — WDP0 : Prescaler bit 0
//!
//! Prescaler (`WDP[3:0]`) maps the 128 kHz WDT oscillator to nominal timeouts:
//!   0=16ms, 1=32ms, 2=64ms, 3=125ms, 4=250ms, 5=500ms, 6=1s, 7=2s,
//!   8=4s, 9=8s. WDP values 10..15 are reserved (treated as the longest 9 mapping).
//!
//! Timing model:
//!   The real WDT runs from a 128 kHz oscillator independent of F_CPU, so a
//!   16ms timeout at 16 MHz is ~256 000 system clocks. For determinism in
//!   tests, this module models the WDT in *system-clock cycles*: each WDP
//!   index has a fixed cycle count from [`WDT_TIMEOUT_CYCLES`]. Tests may
//!   override timeouts via [`AvrWatchdog::set_timeout_cycles`] to keep
//!   firmware tests short.
//!
//! Mode selection (WDIE, WDE):
//!   - WDIE=0, WDE=0: WDT disabled (no countdown).
//!   - WDIE=1, WDE=0: Interrupt mode. Timeout sets WDIF and (if I=1) fires
//!     `WDT_vect`. The timer wraps and continues counting.
//!   - WDIE=0, WDE=1: System reset mode. Timeout resets the CPU and sets
//!     `MCUSR.WDRF`.
//!   - WDIE=1, WDE=1: Interrupt-then-reset mode. First timeout fires the
//!     interrupt and clears WDIE (so the ISR must re-arm by writing WDIE=1
//!     within the timeout window, otherwise the next timeout resets the chip).
//!
//! Timed sequence for changing WDE/WDP:
//!   1. Write WDCE=1 and WDE=1 simultaneously (WDIE bits and prescaler are
//!      preserved on this write).
//!   2. Within 4 system clocks, write the desired WDE and WDP values (with
//!      WDCE=0).
//!
//! WDCE is auto-cleared 4 cycles after being set. Writes to WDE or WDP
//! outside the 4-cycle window are ignored. Writes to WDIE and WDIF do not
//! require the timed sequence.
//!
//! WDR instruction (opcode 0x95A8) resets the WDT countdown via
//! [`AvrWatchdog::wdr_reset`], which the system wires up to the executor.

/// Watchdog timeout interrupt vector (0-indexed). PC = 6 * 2 = 0x0C (word).
/// ATmega328P vector table: 0=RESET, 1=INT0, 2=INT1, 3=PCINT0, 4=PCINT1,
/// 5=PCINT2, **6=WDT**, 7=TIMER2_COMPA, ...
pub const WDT_VECT: u32 = 6;

// WDTCSR bit positions
pub(crate) const WDIF: u8 = 7;
pub(crate) const WDIE: u8 = 6;
pub(crate) const WDP3: u8 = 5;
pub(crate) const WDCE: u8 = 4;
pub(crate) const WDE: u8 = 3;
// WDP[2:0] occupy bits 0..=2

// MCUSR bit positions
pub const MCUSR_WDRF: u8 = 3;
pub const MCUSR_BORF: u8 = 2;
pub const MCUSR_EXTRF: u8 = 1;
pub const MCUSR_PORF: u8 = 0;

/// Default per-prescaler-index timeout, in *system clock* cycles.
///
/// The values are derived from the datasheet's nominal WDT-oscillator
/// timeouts (16ms..8s) scaled to a 16 MHz F_CPU. They are intentionally
/// large for realism; tests typically override via
/// [`AvrWatchdog::set_timeout_cycles`] to keep run times short.
///
/// WDP indices 10..15 are reserved on real hardware; we map them to the
/// longest valid value (index 9 = 8s) to keep the table total.
pub const WDT_TIMEOUT_CYCLES: [u32; 16] = [
    16_000 * 16,    // WDP=0  → 16 ms  → 256_000 cycles
    32_000 * 16,    // WDP=1  → 32 ms
    64_000 * 16,    // WDP=2  → 64 ms
    125_000 * 16,   // WDP=3  → 125 ms
    250_000 * 16,   // WDP=4  → 250 ms
    500_000 * 16,   // WDP=5  → 500 ms
    1_000_000 * 16, // WDP=6  → 1 s
    2_000_000 * 16, // WDP=7  → 2 s
    4_000_000 * 16, // WDP=8  → 4 s
    8_000_000 * 16, // WDP=9  → 8 s
    8_000_000 * 16, // reserved → map to 8 s
    8_000_000 * 16, // reserved
    8_000_000 * 16, // reserved
    8_000_000 * 16, // reserved
    8_000_000 * 16, // reserved
    8_000_000 * 16, // reserved
];

/// Number of system clock cycles WDCE remains set after being armed.
pub const WDCE_WINDOW_CYCLES: u32 = 4;

/// ATmega328P Watchdog Timer peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrWatchdog {
    /// WDTCSR storage. WDCE is exposed here for reads but its lifetime is
    /// also tracked by `wdce_remaining`.
    wdtcsr: u8,
    /// MCUSR storage. Reset-cause flags accumulate until firmware clears them.
    mcusr: u8,
    /// Cycles remaining in the WDCE-open window. 0 means closed.
    wdce_remaining: u32,
    /// System-clock countdown until the current period times out. 0 means the
    /// WDT is disabled (no countdown).
    countdown: u32,
    /// System clocks since the counter was last cleared. Each WDP setting taps
    /// the same counter, so a change keeps the time that has passed.
    elapsed: u64,
    /// The WDTON fuse is programmed.
    always_on: bool,
    /// Per-WDP-index timeout table, in system clocks. Tests can override.
    timeout_cycles: [u32; 16],
    clock: u32,
    /// True when the WDT just timed out and the system should reset the CPU.
    /// Consumed by [`AvrWatchdog::take_pending_reset`].
    pending_reset: bool,
}

impl Default for AvrWatchdog {
    fn default() -> Self {
        Self::new()
    }
}

impl AvrWatchdog {
    /// Timeout can set WDIF or request reset. WDCE aging needs no scheduler
    /// action until firmware touches WDTCSR, which ends the CPU window.
    pub fn next_event_in(&self) -> u64 {
        if self.is_armed() && self.countdown > 0 {
            u64::from(self.countdown)
        } else {
            u64::MAX
        }
    }
    /// True when clocking cannot change this peripheral.
    pub fn tick_idle(&self) -> bool {
        self.wdce_remaining == 0 && (!self.is_armed() || self.countdown == 0)
    }

    /// Advance exactly `n` clocks, OR-ing completion events.
    pub fn advance(&mut self, n: u64) -> bool {
        if self.tick_idle() {
            return false;
        }
        self.advance_armed(n)
    }

    // Only the timeout clock can change WDIF, rearm the timer or request reset.
    #[cold]
    fn advance_armed(&mut self, mut n: u64) -> bool {
        let mut event = false;
        while n > 0 {
            let quiet = n.min(self.next_event_in() - 1);
            self.wdce_remaining -= quiet.min(u64::from(self.wdce_remaining)) as u32;
            if self.is_armed() && self.countdown != 0 {
                self.countdown -= quiet as u32;
                self.elapsed += quiet;
            }
            n -= quiet;
            if n > 0 {
                event |= self.tick();
                n -= 1;
            }
        }
        event
    }

    pub fn new() -> Self {
        Self {
            wdtcsr: 0,
            mcusr: 1 << MCUSR_PORF,
            wdce_remaining: 0,
            countdown: 0,
            elapsed: 0,
            always_on: false,
            timeout_cycles: WDT_TIMEOUT_CYCLES,
            clock: 16_000_000,
            pending_reset: false,
        }
    }

    /// Override the timeout for a given WDP index, in system clocks.
    /// Useful for keeping tests fast (e.g. 16 instead of 256_000).
    pub fn set_timeout_cycles(&mut self, wdp_index: u8, cycles: u32) {
        let idx = (wdp_index & 0x0F) as usize;
        self.timeout_cycles[idx] = cycles;
    }

    /// Current MCUSR value.
    pub fn mcusr(&self) -> u8 {
        self.mcusr
    }

    /// Current WDTCSR value (with the live WDCE bit reflected from `wdce_remaining`).
    pub fn wdtcsr(&self) -> u8 {
        let mut v = self.wdtcsr;
        if self.wdce_remaining > 0 {
            v |= 1 << WDCE;
        } else {
            v &= !(1 << WDCE);
        }
        v
    }

    /// Force `MCUSR.WDRF` (used by the system layer on watchdog system reset).
    pub fn set_wdrf(&mut self) {
        self.mcusr |= 1 << MCUSR_WDRF;
    }

    /// MCUSR flags accumulate until power-on or firmware clears them.
    /// WDRF forces WDE on until cleared (datasheet, WDTCSR bit WDE).
    pub fn reset(&mut self, cause_bit: u8) {
        let mcusr = self.mcusr | (1 << cause_bit);
        *self = Self {
            mcusr,
            timeout_cycles: self.timeout_cycles,
            clock: self.clock,
            always_on: self.always_on,
            ..Self::new()
        };
        if mcusr & (1 << MCUSR_WDRF) != 0 || self.always_on {
            self.wdtcsr = 1 << WDE;
            self.rearm();
        }
    }

    /// Force a specific reset-cause bit set. Used by the system layer to
    /// record power-on / external / brown-out resets when they are modeled.
    /// Apply the WDTON fuse, which locks WDE to 1 and WDIE to 0 (section 11.8.2).
    pub(crate) fn set_always_on(&mut self, on: bool) {
        self.always_on = on;
        if on && !self.reset_mode() {
            self.wdtcsr = self.wdtcsr & !(1 << WDIE) | 1 << WDE;
            self.rearm();
        }
    }

    pub fn set_mcusr_bit(&mut self, bit: u8) {
        self.mcusr |= 1 << bit;
    }

    /// True if the WDT is armed (WDIE or WDE is set).
    pub fn is_armed(&self) -> bool {
        self.wdtcsr & ((1 << WDIE) | (1 << WDE)) != 0
    }

    /// True if the WDT will request a system reset on the next timeout.
    pub fn reset_mode(&self) -> bool {
        self.wdtcsr & (1 << WDE) != 0 && self.wdtcsr & (1 << WDIE) == 0
    }

    /// Current prescaler index (`WDP[3:0]`).
    pub fn wdp(&self) -> u8 {
        let low = self.wdtcsr & 0x07;
        let p3 = (self.wdtcsr >> WDP3) & 0x01;
        low | (p3 << 3)
    }

    /// Cycles remaining in the WDCE-open window (0 if closed).
    pub fn wdce_remaining(&self) -> u32 {
        self.wdce_remaining
    }

    /// Cycles until the next timeout (0 if WDT is disabled).
    pub fn countdown(&self) -> u32 {
        self.countdown
    }

    /// True if a watchdog interrupt is pending the CPU's attention.
    /// Level-triggered on (WDIF=1 && WDIE=1).
    pub fn pending_irq(&self) -> bool {
        self.wdtcsr & (1 << WDIF) != 0 && self.wdtcsr & (1 << WDIE) != 0
    }

    /// Clear WDIF (called on interrupt entry). In interrupt-then-reset mode,
    /// the hardware also clears WDIE on entry, arming a follow-up reset
    /// unless the ISR re-sets WDIE within the timeout window.
    pub fn clear_irq(&mut self) {
        let was_interrupt_then_reset =
            self.wdtcsr & (1 << WDIE) != 0 && self.wdtcsr & (1 << WDE) != 0;
        self.wdtcsr &= !(1 << WDIF);
        if was_interrupt_then_reset {
            self.wdtcsr &= !(1 << WDIE);
        }
    }

    /// Consume and return the pending-reset flag. The system layer calls this
    /// each step and, when true, performs the CPU reset.
    pub fn take_pending_reset(&mut self) -> bool {
        let r = self.pending_reset;
        self.pending_reset = false;
        r
    }

    /// Peek at the pending-reset flag without consuming it. The system layer
    /// uses this to detect that a watchdog reset must preempt other pending
    /// IRQs before they are dispatched.
    pub fn reset_pending(&self) -> bool {
        self.pending_reset
    }

    /// Force the countdown to a given value (test/debug helper).
    #[doc(hidden)]
    pub fn set_countdown_for_test(&mut self, value: u32) {
        self.countdown = value;
    }

    /// Force a pending-reset latch (test/debug helper).
    #[doc(hidden)]
    pub fn force_pending_reset_for_test(&mut self) {
        self.pending_reset = true;
    }

    /// Reset the countdown to the full period (WDR instruction).
    ///
    /// Also clears any `pending_reset` latched on the same step. Real hardware
    /// feeds the dog *inside* the WDR instruction's execution, so it is
    /// impossible for a WDT timeout to actually occur on the same cycle the
    /// CPU is executing WDR. In the emulator the step ticks the WDT before
    /// invoking `wdr_reset()`, so if the countdown was 1 we would have latched
    /// `pending_reset` first; clearing it here matches hardware semantics.
    pub fn wdr_reset(&mut self) {
        if self.is_armed() {
            self.rearm();
        }
        self.pending_reset = false;
    }

    /// Compute the configured period in system clocks.
    fn current_period(&self) -> u32 {
        crate::system::clock::rescale(
            self.timeout_cycles[self.wdp() as usize].into(),
            16_000_000,
            self.clock,
        ) as u32
    }
    pub(crate) fn retime(&mut self, old: u32, hz: u32) {
        self.clock = hz;
        self.countdown = crate::system::clock::rescale(self.countdown.into(), old, hz) as u32;
        self.elapsed = crate::system::clock::rescale(self.elapsed, old, hz);
    }

    /// Clear the counter.
    fn rearm(&mut self) {
        self.elapsed = 0;
        self.countdown = self.current_period();
    }

    /// Start the next period without clearing the counter.
    fn next_tap(&mut self) {
        let period = u64::from(self.current_period().max(1));
        self.countdown = (period - self.elapsed % period) as u32;
    }

    /// Advance the watchdog by one system clock.
    /// Returns true if a timeout event occurred this cycle (interrupt, reset,
    /// or interrupt-then-reset arming).
    pub fn tick(&mut self) -> bool {
        // Age the WDCE window first; a write that armed WDCE this cycle keeps
        // its full 4-cycle budget for the *next* tick.
        if self.wdce_remaining > 0 {
            self.wdce_remaining -= 1;
        }
        if !self.is_armed() || self.countdown == 0 {
            return false;
        }
        self.countdown -= 1;
        self.elapsed += 1;
        if self.countdown > 0 {
            return false;
        }
        // Timeout reached.
        let in_interrupt = self.wdtcsr & (1 << WDIE) != 0;
        let in_reset = self.wdtcsr & (1 << WDE) != 0;
        // An interrupt that still waits since the previous time-out resets the chip.
        if in_reset && (!in_interrupt || self.wdtcsr & (1 << WDIF) != 0) {
            self.pending_reset = true;
        } else {
            self.wdtcsr |= 1 << WDIF;
            self.next_tap();
        }
        true
    }

    /// Read-only I/O register read (no side effects).
    pub fn io_read_raw(&self, addr: u32) -> Option<u8> {
        match addr {
            0x54 => Some(self.mcusr),
            0x60 => Some(self.wdtcsr()),
            _ => None,
        }
    }

    /// Handle an I/O register write. Returns true if the address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0x54 => {
                // MCUSR reset-cause flags (PORF, EXTRF, BORF, WDRF — bits 0..=3)
                // are set by hardware on the corresponding reset event and
                // can only be cleared by firmware. The datasheet semantics
                // are: writing 0 to a bit clears it, writing 1 keeps the
                // current value. Firmware cannot synthesize a reset flag by
                // writing 1 to a bit that is currently 0. Reserved bits 4..=7
                // remain 0.
                self.mcusr &= value & 0x0F;
                true
            }
            0x60 => {
                self.write_wdtcsr(value);
                true
            }
            _ => false,
        }
    }

    /// Clearing WDE or changing WDP takes the timed sequence; setting WDE does
    /// not (section 11.9.2). WDRF and WDTON keep WDE at 1.
    fn write_wdtcsr(&mut self, value: u8) {
        const WDP: u8 = 1 << WDP3 | 7;
        let old = self.wdtcsr;
        let mut new = old & !(value & 1 << WDIF) & !(1 << WDIE) | value & (1 << WDIE | 1 << WDE);
        if value & (1 << WDCE | 1 << WDE) == 1 << WDCE | 1 << WDE {
            self.wdce_remaining = WDCE_WINDOW_CYCLES;
        } else if self.wdce_remaining > 0 {
            self.wdce_remaining = 0;
            new = new & !(1 << WDE | WDP) | value & (1 << WDE | WDP);
        }
        if self.mcusr & (1 << MCUSR_WDRF) != 0 || self.always_on {
            new |= 1 << WDE;
        }
        if self.always_on {
            new &= !(1 << WDIE);
        }

        let was_armed = self.is_armed();
        self.wdtcsr = new;
        if !self.is_armed() {
            self.countdown = 0;
        } else if !was_armed {
            self.rearm();
        } else if (old ^ new) & WDP != 0 {
            self.next_tap();
        }
    }
}

impl mimop::state::RestoreState for AvrWatchdog {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Convenience: create a WDT with tiny per-index timeouts so tests run fast.
    fn fast_wdt() -> AvrWatchdog {
        let mut w = AvrWatchdog::new();
        for i in 0..16 {
            w.set_timeout_cycles(i, 16);
        }
        w
    }

    #[test]
    fn disabled_by_default() {
        let mut w = AvrWatchdog::new();
        assert!(!w.is_armed());
        for _ in 0..1000 {
            assert!(!w.tick(), "no timeout when disabled");
        }
        assert!(!w.take_pending_reset());
    }

    #[test]
    fn reset_mode_fires_pending_reset_at_timeout() {
        let mut w = fast_wdt();
        // Arm with WDE=1, WDP=0 (16 cycles).
        // Need timed sequence: write WDCE|WDE, then WDE+WDP.
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, 1 << WDE);
        assert!(w.is_armed());
        assert!(w.reset_mode());
        // 15 ticks: no timeout.
        for _ in 0..15 {
            assert!(!w.tick(), "no timeout before deadline");
        }
        assert!(w.tick(), "timeout on 16th tick");
        assert!(w.take_pending_reset(), "reset request latched");
        assert!(!w.take_pending_reset(), "consumed once");
    }

    #[test]
    fn interrupt_mode_sets_wdif_and_repeats() {
        let mut w = fast_wdt();
        // WDIE=1, WDE=0 → interrupt mode. WDIE is freely writable.
        w.io_write(0x60, 1 << WDIE);
        assert!(w.is_armed());
        assert!(!w.reset_mode());
        for _ in 0..16 {
            w.tick();
        }
        assert!(w.wdtcsr() & (1 << WDIF) != 0, "WDIF set");
        assert!(w.pending_irq());
        assert!(!w.take_pending_reset(), "no reset in interrupt mode");

        // Clear WDIF via ISR entry; counter re-armed and counts again.
        w.clear_irq();
        assert!(w.wdtcsr() & (1 << WDIF) == 0);
        assert!(
            w.wdtcsr() & (1 << WDIE) != 0,
            "WDIE preserved in pure interrupt mode"
        );
        for _ in 0..16 {
            w.tick();
        }
        assert!(w.wdtcsr() & (1 << WDIF) != 0, "WDIF set again");
    }

    #[test]
    fn interrupt_then_reset_first_timeout_is_interrupt() {
        let mut w = fast_wdt();
        // WDIE=1, WDE=1 → first timeout fires interrupt, ISR entry clears WDIE.
        // Both bits set in the same write needs the timed sequence (WDE part).
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, (1 << WDIE) | (1 << WDE));
        for _ in 0..16 {
            w.tick();
        }
        assert!(w.pending_irq(), "interrupt fires first");
        assert!(
            !w.take_pending_reset(),
            "first timeout did not request reset"
        );

        // ISR entry clears both WDIF and WDIE (interrupt-then-reset semantics).
        w.clear_irq();
        assert!(w.wdtcsr() & (1 << WDIE) == 0, "WDIE cleared on ISR entry");
        assert!(w.wdtcsr() & (1 << WDE) != 0, "WDE still set");

        // Next timeout requests a reset (pure WDE mode now).
        for _ in 0..16 {
            w.tick();
        }
        assert!(
            w.take_pending_reset(),
            "second timeout resets if ISR did not re-arm WDIE"
        );
    }

    #[test]
    fn wdr_resets_countdown() {
        let mut w = fast_wdt();
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, 1 << WDE);
        for _ in 0..8 {
            w.tick();
        }
        assert_eq!(w.countdown(), 8);
        w.wdr_reset();
        assert_eq!(w.countdown(), 16, "WDR re-arms to full period");
        for _ in 0..15 {
            assert!(!w.tick(), "no timeout 15 cycles after WDR");
        }
        assert!(w.tick(), "timeout exactly 16 cycles after WDR");
    }

    #[test]
    fn only_clearing_wde_requires_the_timed_sequence() {
        let mut w = fast_wdt();
        w.io_write(0x60, 1 << WDE);
        assert!(w.reset_mode());
        w.io_write(0x60, 0);
        assert!(w.reset_mode());
        w.io_write(0x60, 1 << WDCE | 1 << WDE);
        w.io_write(0x60, 0);
        assert!(!w.is_armed());
    }

    /// Table 11-2: the sequence of avr-libc selects 8 s from the first period on.
    #[test]
    fn a_new_prescaler_applies_to_the_running_period() {
        let mut w = AvrWatchdog::new();
        w.io_write(0x60, 1 << WDCE | 1 << WDE);
        w.advance(1);
        w.io_write(0x60, 1 << WDIE | 1 << WDP3 | 1);
        assert_eq!(w.next_event_in(), 8_000_000 * 16 - 1);
    }

    /// "a change in the WDP bits can result in a time-out when switching to a
    /// shorter time-out period" (section 11.8.2).
    #[test]
    fn a_shorter_period_ends_at_the_next_tap() {
        let mut w = AvrWatchdog::new();
        w.set_timeout_cycles(0, 16);
        w.set_timeout_cycles(1, 32);
        w.io_write(0x60, 1 << WDCE | 1 << WDE);
        w.io_write(0x60, 1 << WDE | 1);
        w.advance(20);
        w.io_write(0x60, 1 << WDCE | 1 << WDE);
        w.io_write(0x60, 1 << WDE);
        assert_eq!(w.next_event_in(), 12);
    }

    /// "If the interrupt is not executed before the next time-out, a System
    /// Reset will be applied." (section 11.9.2)
    #[test]
    fn a_pending_interrupt_turns_the_next_timeout_into_a_reset() {
        let mut w = fast_wdt();
        w.set_timeout_cycles(0, 16);
        w.io_write(0x60, 1 << WDIE | 1 << WDE);
        w.advance(16);
        assert!(w.pending_irq() && !w.reset_pending());
        w.advance(15);
        assert!(!w.reset_pending());
        w.advance(1);
        assert!(w.take_pending_reset());
    }

    #[test]
    fn wdrf_and_wdton_hold_wde() {
        let mut w = fast_wdt();
        w.reset(MCUSR_WDRF);
        w.io_write(0x60, 1 << WDCE | 1 << WDE);
        w.io_write(0x60, 0);
        assert!(w.reset_mode(), "WDRF is set");
        w.io_write(0x54, 0);
        w.io_write(0x60, 1 << WDCE | 1 << WDE);
        w.io_write(0x60, 0);
        assert!(!w.is_armed());

        w.set_always_on(true);
        w.io_write(0x60, 1 << WDCE | 1 << WDE);
        w.io_write(0x60, 1 << WDIE | 5);
        assert!(w.reset_mode());
        assert_eq!(w.wdp(), 5);
        w.reset(MCUSR_EXTRF);
        assert!(w.reset_mode());
    }

    #[test]
    fn timed_sequence_required_for_wdp_change() {
        let mut w = fast_wdt();
        // Arm with WDP=0.
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, 1 << WDE);
        assert_eq!(w.wdp(), 0);
        // Plain write trying to change WDP outside the window → ignored.
        w.io_write(0x60, (1 << WDE) | 0x05);
        assert_eq!(w.wdp(), 0, "WDP change without timed sequence ignored");
    }

    #[test]
    fn wdce_auto_clears_after_four_cycles() {
        let mut w = fast_wdt();
        // Arm WDCE.
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        assert!(w.wdtcsr() & (1 << WDCE) != 0, "WDCE bit reads back set");
        assert_eq!(w.wdce_remaining(), WDCE_WINDOW_CYCLES);
        for _ in 0..WDCE_WINDOW_CYCLES {
            w.tick();
        }
        assert_eq!(w.wdce_remaining(), 0);
        assert!(w.wdtcsr() & (1 << WDCE) == 0, "WDCE clears after 4 cycles");
        // Now a write outside the window must be ignored.
        w.io_write(0x60, (1 << WDE) | 0x07);
        assert_eq!(w.wdp(), 0, "WDP change too late is ignored");
    }

    #[test]
    fn wdif_write_one_to_clear() {
        let mut w = fast_wdt();
        w.io_write(0x60, 1 << WDIE);
        for _ in 0..16 {
            w.tick();
        }
        assert!(w.wdtcsr() & (1 << WDIF) != 0);
        // Write 1 to WDIF, preserve WDIE.
        w.io_write(0x60, (1 << WDIF) | (1 << WDIE));
        assert!(w.wdtcsr() & (1 << WDIF) == 0, "WDIF cleared by write-1");
    }

    #[test]
    fn wdif_write_zero_preserves() {
        let mut w = fast_wdt();
        w.io_write(0x60, 1 << WDIE);
        for _ in 0..16 {
            w.tick();
        }
        // Write only WDIE (0 to WDIF).
        w.io_write(0x60, 1 << WDIE);
        assert!(
            w.wdtcsr() & (1 << WDIF) != 0,
            "WDIF preserved when writing 0"
        );
    }

    #[test]
    fn disabling_via_timed_sequence() {
        let mut w = fast_wdt();
        // Arm with WDE=1.
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, 1 << WDE);
        assert!(w.is_armed());
        // Disable: write WDCE|WDE, then 0.
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, 0);
        assert!(!w.is_armed());
        for _ in 0..1000 {
            assert!(!w.tick());
        }
    }

    #[test]
    fn mcusr_write_clears_flags() {
        let mut w = AvrWatchdog::new();
        w.set_wdrf();
        assert!(w.mcusr() & (1 << MCUSR_WDRF) != 0);
        // Firmware clears MCUSR before re-enabling WDT.
        w.io_write(0x54, 0);
        assert_eq!(w.mcusr(), 0);
    }

    #[test]
    fn mcusr_write_one_cannot_set_reset_flag() {
        // Hardware sets MCUSR bits only on reset events. Firmware writing 1
        // to a currently-0 bit must NOT synthesize a reset cause.
        let mut w = AvrWatchdog::new();
        assert_eq!(w.mcusr(), 1 << MCUSR_PORF);
        // Firmware writes 0xFF: no bit should turn on.
        w.io_write(0x54, 0xFF);
        assert_eq!(
            w.mcusr(),
            1 << MCUSR_PORF,
            "writing 1 to MCUSR must not set flags"
        );
    }

    #[test]
    fn mcusr_write_one_preserves_existing_flag() {
        // Writing 1 to an MCUSR bit that is already 1 keeps it set.
        let mut w = AvrWatchdog::new();
        w.set_wdrf();
        assert!(w.mcusr() & (1 << MCUSR_WDRF) != 0);
        // Write 0xFF: WDRF stays set (write-1-to-keep), other (already 0) stay 0.
        w.io_write(0x54, 0xFF);
        assert_eq!(w.mcusr(), (1 << MCUSR_PORF) | (1 << MCUSR_WDRF));
    }

    #[test]
    fn mcusr_selective_clear_keeps_other_flags() {
        // Multiple reset-cause flags set; firmware clears only WDRF.
        let mut w = AvrWatchdog::new();
        w.set_mcusr_bit(MCUSR_WDRF);
        w.set_mcusr_bit(MCUSR_PORF);
        assert_eq!(w.mcusr(), (1 << MCUSR_WDRF) | (1 << MCUSR_PORF));
        // Clear WDRF (bit 3) while keeping PORF (bit 0): write 0 to bit 3, 1 to bit 0.
        let write_val: u8 = !(1u8 << MCUSR_WDRF);
        w.io_write(0x54, write_val);
        assert_eq!(w.mcusr(), 1 << MCUSR_PORF, "WDRF cleared, PORF preserved");
    }

    #[test]
    fn mcusr_reserved_bits_stay_zero() {
        // Reserved bits 4..=7 must remain 0 regardless of writes.
        let mut w = AvrWatchdog::new();
        w.io_write(0x54, 0xFF);
        assert_eq!(w.mcusr() & 0xF0, 0, "reserved bits must read as 0");
    }

    #[test]
    fn changing_prescaler_in_window_keeps_the_counter() {
        let mut w = fast_wdt();
        w.set_timeout_cycles(0, 16);
        w.set_timeout_cycles(5, 80);
        // Arm with WDP=0.
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, 1 << WDE);
        for _ in 0..8 {
            w.tick();
        }
        // Re-open window and change WDP to 5.
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, (1 << WDE) | 0x05);
        assert_eq!(w.wdp(), 5);
        assert_eq!(w.countdown(), 72, "the new setting taps the same counter");
    }

    #[test]
    fn wdp3_bit_decoded_correctly() {
        let mut w = fast_wdt();
        // WDP=9 = 0b1001 → low=001, WDP3=1.
        w.io_write(0x60, (1 << WDCE) | (1 << WDE));
        w.io_write(0x60, (1 << WDE) | (1 << WDP3) | 0x01);
        assert_eq!(w.wdp(), 9);
    }

    #[test]
    fn wdr_on_disarmed_wdt_does_nothing() {
        let mut w = fast_wdt();
        w.wdr_reset();
        assert_eq!(w.countdown(), 0);
        for _ in 0..1000 {
            assert!(!w.tick());
        }
    }

    #[test]
    fn enabling_wdie_starts_countdown() {
        let mut w = fast_wdt();
        // WDIE write is allowed without timed sequence.
        w.io_write(0x60, 1 << WDIE);
        assert!(w.is_armed());
        assert_eq!(w.countdown(), 16, "WDIE arming starts the counter");
    }

    // === Property tests ===
    use proptest::prelude::*;

    proptest! {
        /// A reset-mode timeout always raises pending_reset within `period` ticks
        /// of arming, for any small prescaler index and override period.
        #[test]
        fn prop_reset_fires_within_period(wdp in 0u8..10, period in 1u32..200) {
            let mut w = AvrWatchdog::new();
            w.set_timeout_cycles(wdp, period);
            // Arm via timed sequence with WDP=wdp.
            let arm1 = (1 << WDCE) | (1 << WDE);
            let lo = wdp & 0x07;
            let hi = (wdp >> 3) & 0x01;
            let arm2 = (1 << WDE) | lo | (hi << WDP3);
            w.io_write(0x60, arm1);
            w.io_write(0x60, arm2);
            for _ in 0..period - 1 {
                prop_assert!(!w.tick(), "no early timeout");
            }
            prop_assert!(w.tick(), "timeout exactly on period");
            prop_assert!(w.take_pending_reset(), "reset latched");
        }

        /// In pure interrupt mode the WDT re-arms after each timeout and never
        /// requests a reset.
        #[test]
        fn prop_interrupt_mode_no_reset(period in 1u32..50, ticks in 0u32..500) {
            let mut w = AvrWatchdog::new();
            w.set_timeout_cycles(0, period);
            w.io_write(0x60, 1 << WDIE);
            for _ in 0..ticks {
                w.tick();
                w.clear_irq(); // assume ISR runs immediately
            }
            prop_assert!(!w.take_pending_reset(), "pure interrupt mode never resets");
        }
    }
}
