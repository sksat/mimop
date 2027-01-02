//! ATmega328P Analog Comparator (AC).
//!
//! Register addresses (data memory):
//!   ACSR  = 0x50 (control/status: ACD, ACBG, ACO, ACI, ACIE, ACIC, `ACIS[1:0]`)
//!   DIDR1 = 0x7F (digital input disable for AIN0/AIN1)
//!
//! ADCSRB (0x7B) is owned by the ADC peripheral; only its ACME bit (bit 6) is
//! consulted by the comparator to decide whether the negative input comes from
//! AIN1 (ACME=0 or ADC enabled) or from the ADC mux (ACME=1, ADC disabled,
//! MUX selects an analog channel).
//!
//! Model (deterministic, virtual time, millivolt-quantized):
//!   Both inputs (AIN0, AIN1) are voltages in mV injected by the testbench.
//!   ACBG=1 forces the positive input to the internal 1.1V bandgap.
//!   The output ACO is the strict comparison `positive_mV > negative_mV`. Ties
//!   resolve to ACO=0 — the real comparator's behavior near equality is undefined,
//!   but a deterministic tie-break is necessary for reproducible tests.
//!   ACD=1 disables the comparator entirely: ACO is forced to 0, ACI cannot set,
//!   and no interrupt fires.
//!
//! Interrupt:
//!   `ACIS[1:0]` selects the edge that latches ACI:
//!     00 → toggle (any change in ACO)
//!     01 → reserved (treated as no-edge: ACI never sets via the sense logic)
//!     10 → falling edge of ACO (1→0)
//!     11 → rising edge of ACO (0→1)
//!   With ACIE=1 and ACI=1, the ANALOG_COMP vector (vector 23 zero-indexed) is
//!   taken. ACI is write-1-to-clear and auto-cleared on interrupt entry.
//!
//! ACIC routes the comparator output to Timer1 input capture.

/// Analog Comparator interrupt vector (0-indexed).
/// PC = 23 * 2 = 0x2E (word) for the JMP at flash byte 0x5C.
pub const ANALOG_COMP_VECT: u32 = 23;

/// Internal 1.1V bandgap reference in millivolts.
pub const BANDGAP_MV: u32 = 1100;

// ACSR bit positions
const ACD: u8 = 7; // Analog Comparator Disable
const ACBG: u8 = 6; // Analog Comparator Bandgap Select
const ACO: u8 = 5; // Analog Comparator Output (read-only)
const ACI: u8 = 4; // Analog Comparator Interrupt Flag (write-1-to-clear)
const ACIE: u8 = 3; // Analog Comparator Interrupt Enable
const ACIC: u8 = 2; // Analog Comparator Input Capture Enable
const ACIS_MASK: u8 = 0x03; // ACIS[1:0] interrupt sense

// ACSR write mask: ACO (bit 5) is read-only and ignored on writes.
const ACSR_WRITE_MASK: u8 = !(1 << ACO);

// DIDR1 valid bits: AIN0D (bit 0) and AIN1D (bit 1). Other bits are reserved.
const DIDR1_MASK: u8 = 0x03;

// ACIS encodings
const ACIS_TOGGLE: u8 = 0b00;
// 0b01 is reserved on real hardware. We treat it as a no-op (no edge ever fires
// via the sense logic). Firmware that writes the reserved encoding gets a stable,
// predictable response.
const ACIS_RESERVED: u8 = 0b01;
const ACIS_FALLING: u8 = 0b10;
const ACIS_RISING: u8 = 0b11;

/// ATmega328P Analog Comparator peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrAnalogComparator {
    /// ACSR (without ACO; ACO is recomputed on every observation).
    acsr: u8,
    /// DIDR1 — digital input disable for AIN0/AIN1.
    didr1: u8,
    /// Injected AIN0 input voltage in millivolts.
    ain0_mv: u32,
    /// Injected AIN1 input voltage in millivolts.
    ain1_mv: u32,
    /// Injected negative input from the ADC mux (used when ACME=1, ADEN=0).
    /// Selected externally — this peripheral does not own the mux.
    adc_mux_mv: u32,
    /// Last observed ACO value, for edge detection across ticks.
    last_aco: bool,
}

impl Default for AvrAnalogComparator {
    fn default() -> Self {
        Self::new()
    }
}

impl AvrAnalogComparator {
    pub fn reset(&mut self) {
        *self = Self {
            ain0_mv: self.ain0_mv,
            ain1_mv: self.ain1_mv,
            adc_mux_mv: self.adc_mux_mv,
            ..Self::new()
        };
        self.last_aco = self.compute_aco(false, false, None);
    }
    /// A grounded positive input cannot rise for any ADC mux selection.
    pub(crate) fn stable_low(&self) -> bool {
        !self.last_aco && self.ain0_mv == 0 && self.acsr & (1 << ACBG) == 0
    }

    /// A changed output updates last_aco and may set ACI on the next tick.
    pub fn observation_would_change(&self, acme: bool, aden: bool, adc_mv: Option<u32>) -> bool {
        self.compute_aco(acme, aden, adc_mv) != self.last_aco
    }
    /// Advance with fixed ADC mux inputs. Subsequent ticks are idempotent.
    pub fn advance(&mut self, n: u64, acme: bool, aden: bool, adc_mv: Option<u32>) -> bool {
        n > 0 && self.tick(acme, aden, adc_mv)
    }

    pub fn new() -> Self {
        Self {
            acsr: 0,
            didr1: 0,
            ain0_mv: 0,
            ain1_mv: 0,
            adc_mux_mv: 0,
            last_aco: false,
        }
    }

    /// Inject AIN0 input voltage in mV.
    pub fn set_ain0_mv(&mut self, mv: u32) {
        self.ain0_mv = mv;
    }

    /// Inject AIN1 input voltage in mV.
    pub fn set_ain1_mv(&mut self, mv: u32) {
        self.ain1_mv = mv;
    }

    /// Inject a fallback negative-input voltage for ACME=1 && ADEN=0 used only
    /// when the caller passes `None` for the ADC-supplied mV (i.e. when the AC
    /// is being unit-tested without an `AvrAdc` wired up). When the system
    /// wires the ADC peripheral it supplies the live `selected_channel_mv()`
    /// each tick, and that takes precedence over this fallback.
    pub fn set_adc_mux_mv(&mut self, mv: u32) {
        self.adc_mux_mv = mv;
    }

    /// Whether the AC is enabled (ACD=0).
    pub fn is_enabled(&self) -> bool {
        self.acsr & (1 << ACD) == 0
    }

    /// Whether firmware set up the comparator for the input AIN`n`. ACD alone
    /// does not tell, because the comparator is on after reset.
    pub(crate) fn uses_input(&self, n: u8) -> bool {
        self.is_enabled()
            && (self.acsr & (1 << ACIE | 1 << ACIC) != 0 || self.didr1 & (1 << n) != 0)
            && (n != 0 || self.acsr & (1 << ACBG) == 0)
    }

    /// Select the comparator as the Timer1 capture input.
    pub fn acic_enabled(&self) -> bool {
        self.acsr & (1 << ACIC) != 0
    }

    /// Compute the positive-input voltage.
    fn positive_mv(&self) -> u32 {
        if self.acsr & (1 << ACBG) != 0 {
            BANDGAP_MV
        } else {
            self.ain0_mv
        }
    }

    /// Compute the negative-input voltage given the ADCSRB.ACME and ADCSRA.ADEN
    /// bits provided by the ADC peripheral. ACME=1 and ADEN=0 routes the ADC mux
    /// to the negative input; otherwise AIN1 is used.
    ///
    /// `adc_mv` is the physical voltage currently selected by the ADC mux
    /// (ADMUX.MUX[3:0]). When provided, it takes precedence over the
    /// AC-internal `adc_mux_mv` fallback so that ADMUX changes on the ADC side
    /// are observed by the comparator. `None` falls back to `adc_mux_mv` for
    /// direct-injection tests that don't wire the ADC.
    fn negative_mv(&self, acme: bool, aden: bool, adc_mv: Option<u32>) -> u32 {
        if acme && !aden {
            adc_mv.unwrap_or(self.adc_mux_mv)
        } else {
            self.ain1_mv
        }
    }

    /// Current comparator output.
    pub fn compute_aco(&self, acme: bool, aden: bool, adc_mv: Option<u32>) -> bool {
        if !self.is_enabled() {
            return false;
        }
        self.positive_mv() > self.negative_mv(acme, aden, adc_mv)
    }

    /// Advance one system clock. Evaluates ACO, latches edges into ACI per ACIS,
    /// and updates the stored last-ACO. Returns true if ACI transitioned to set
    /// on this tick (useful for tests).
    ///
    /// The caller must pass the current ADCSRB.ACME and ADCSRA.ADEN bits so the
    /// negative-input source is consistent with the ADC peripheral's state, plus
    /// the ADC-mux selected voltage (mV) when ACME routes it.
    pub fn tick(&mut self, acme: bool, aden: bool, adc_mv: Option<u32>) -> bool {
        let aco = self.compute_aco(acme, aden, adc_mv);
        let prev_aci = self.acsr & (1 << ACI) != 0;

        let edge_match = if !self.is_enabled() {
            false
        } else {
            match self.acsr & ACIS_MASK {
                ACIS_TOGGLE => aco != self.last_aco,
                ACIS_FALLING => self.last_aco && !aco,
                ACIS_RISING => !self.last_aco && aco,
                ACIS_RESERVED => false,
                _ => false,
            }
        };

        if edge_match {
            self.acsr |= 1 << ACI;
        }

        self.last_aco = aco;

        !prev_aci && (self.acsr & (1 << ACI) != 0)
    }

    /// Synthesize the ACSR value with ACO recomputed live for an observer.
    /// Uses the supplied ACME/ADEN/ADC-mux mV to derive ACO so the value is
    /// consistent with the ADC peripheral state at read time.
    fn acsr_with_aco(&self, acme: bool, aden: bool, adc_mv: Option<u32>) -> u8 {
        let base = self.acsr & !(1 << ACO);
        if self.compute_aco(acme, aden, adc_mv) {
            base | (1 << ACO)
        } else {
            base
        }
    }

    /// Whether an AC interrupt is pending (ACIE && ACI && enabled).
    /// ACD=1 inhibits the interrupt even if ACI happens to be set (per datasheet
    /// "Comparator Output (ACO)" / disable behavior).
    pub fn pending_irq(&self) -> bool {
        self.is_enabled() && self.acsr & (1 << ACI) != 0 && self.acsr & (1 << ACIE) != 0
    }

    /// Clear the ACI flag (called on interrupt entry).
    pub fn clear_irq(&mut self) {
        self.acsr &= !(1 << ACI);
    }

    pub(crate) fn didr1(&self) -> u8 {
        self.didr1
    }

    /// Side-effect-free read of ACSR / DIDR1 (for the bus snapshot path).
    /// Caller supplies ACME/ADEN and the ADC-mux selected mV (when ACME routes
    /// it) to compute the live ACO bit. Returns None for unhandled addresses.
    pub fn io_read_raw(
        &self,
        addr: u32,
        acme: bool,
        aden: bool,
        adc_mv: Option<u32>,
    ) -> Option<u8> {
        match addr {
            0x50 => Some(self.acsr_with_aco(acme, aden, adc_mv)),
            0x7F => Some(self.didr1),
            _ => None,
        }
    }

    /// Handle an I/O register write. Returns true if the address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0x50 => {
                // ACO (bit 5) is read-only; ignore the write bit for it.
                // ACI (bit 4) is write-1-to-clear: a 1 clears it, a 0 preserves it.
                let old_aci = self.acsr & (1 << ACI);
                let mut new = value & ACSR_WRITE_MASK;
                if value & (1 << ACI) == 0 {
                    // Preserve the existing ACI.
                    new = (new & !(1 << ACI)) | old_aci;
                } else {
                    new &= !(1 << ACI);
                }
                self.acsr = new;
                true
            }
            0x7F => {
                self.didr1 = value & DIDR1_MASK;
                true
            }
            _ => false,
        }
    }
}

impl mimop::state::RestoreState for AvrAnalogComparator {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: ACME=0, ADEN=0 — the default "AIN1 is the negative input" mode.
    const NO_ACME: bool = false;
    const NO_ADEN: bool = false;

    /// Enable the comparator (clear ACD); ACIS=00 toggle by default.
    fn enabled_ac() -> AvrAnalogComparator {
        let mut ac = AvrAnalogComparator::new();
        ac.io_write(0x50, 0); // ACD=0, ACIE=0, ACIS=00
        // Seed last_aco to the current state so the first tick doesn't fire a
        // spurious edge for tests that only care about subsequent transitions.
        let _ = ac.tick(NO_ACME, NO_ADEN, None);
        ac
    }

    #[test]
    fn aco_high_when_positive_greater_than_negative() {
        let mut ac = enabled_ac();
        ac.set_ain0_mv(2000);
        ac.set_ain1_mv(1000);
        assert!(ac.compute_aco(NO_ACME, NO_ADEN, None));
        assert!(ac.io_read_raw(0x50, NO_ACME, NO_ADEN, None).unwrap() & (1 << 5) != 0);
    }

    #[test]
    fn aco_low_when_positive_less_than_negative() {
        let mut ac = enabled_ac();
        ac.set_ain0_mv(1000);
        ac.set_ain1_mv(2000);
        assert!(!ac.compute_aco(NO_ACME, NO_ADEN, None));
        assert_eq!(
            ac.io_read_raw(0x50, NO_ACME, NO_ADEN, None).unwrap() & (1 << 5),
            0
        );
    }

    #[test]
    fn aco_low_on_equal_inputs() {
        let mut ac = enabled_ac();
        ac.set_ain0_mv(1500);
        ac.set_ain1_mv(1500);
        // Deterministic tie-break: equal voltages produce ACO=0.
        assert!(!ac.compute_aco(NO_ACME, NO_ADEN, None));
    }

    #[test]
    fn disabled_forces_aco_zero() {
        let mut ac = AvrAnalogComparator::new();
        ac.set_ain0_mv(3000);
        ac.set_ain1_mv(500);
        ac.io_write(0x50, 1 << 7); // ACD=1
        assert!(
            !ac.compute_aco(NO_ACME, NO_ADEN, None),
            "ACD=1 forces ACO=0"
        );
        // Even with ACIE+ACI somehow set, IRQ must not be pending.
        ac.acsr |= (1 << 4) | (1 << 3); // ACI + ACIE
        assert!(!ac.pending_irq(), "disabled AC never asserts IRQ");
    }

    #[test]
    fn bandgap_overrides_ain0() {
        let mut ac = enabled_ac();
        ac.set_ain0_mv(50); // Below bandgap on purpose
        ac.set_ain1_mv(900);
        // ACBG=0 first: AIN0 (50mV) < AIN1 (900mV) → ACO=0.
        assert!(!ac.compute_aco(NO_ACME, NO_ADEN, None));
        // Set ACBG=1: positive becomes 1100mV > 900mV → ACO=1.
        ac.io_write(0x50, 1 << 6);
        assert!(ac.compute_aco(NO_ACME, NO_ADEN, None));
        // Push AIN1 above bandgap → ACO=0.
        ac.set_ain1_mv(1200);
        assert!(!ac.compute_aco(NO_ACME, NO_ADEN, None));
    }

    #[test]
    fn acme_routes_adc_mux_to_negative_when_aden_zero() {
        let mut ac = enabled_ac();
        ac.set_ain0_mv(1500);
        ac.set_ain1_mv(100); // ignored when ACME=1, ADEN=0
        ac.set_adc_mux_mv(2000);
        // With ACME=1, ADEN=0: negative = 2000mV → ACO=0.
        assert!(!ac.compute_aco(true, false, None));
        // With ACME=1 but ADEN=1: AIN1 is used (100mV) → ACO=1.
        assert!(ac.compute_aco(true, true, None));
        // With ACME=0: AIN1 is used regardless → ACO=1.
        assert!(ac.compute_aco(false, false, None));
    }

    #[test]
    fn acme_uses_adc_provided_mv_when_supplied() {
        // When ACME=1 && ADEN=0, an externally-supplied ADC-mux mV (e.g. from the
        // ADC peripheral resolving its ADMUX selection) must take precedence over
        // the AC-internal fallback. The internal `set_adc_mux_mv` value is a
        // testbench-only direct injection; once the ADC layer is wired, ADMUX
        // changes there must be observable here.
        let mut ac = enabled_ac();
        ac.set_ain0_mv(2000);
        ac.set_ain1_mv(0); // would route through, but ACME=1 routes mux
        ac.set_adc_mux_mv(500); // would make ACO=1; ADC-supplied value must win
        // ADC supplies 3000mV → AIN0 (2000) < 3000 → ACO=0.
        assert!(
            !ac.compute_aco(true, false, Some(3000)),
            "ADC-supplied mV overrides AC-internal adc_mux_mv"
        );
        // ADC supplies 500mV (matches internal); AIN0 (2000) > 500 → ACO=1.
        assert!(ac.compute_aco(true, false, Some(500)));
        // None falls back to the internal adc_mux_mv (500); AIN0 > 500 → ACO=1.
        assert!(ac.compute_aco(true, false, None));
    }

    #[test]
    fn acme_ignores_adc_mv_when_aden_set() {
        // ADEN=1 disables the ACME → mux routing per datasheet: the negative
        // input falls back to AIN1 regardless of any ADC-supplied mV.
        let mut ac = enabled_ac();
        ac.set_ain0_mv(2000);
        ac.set_ain1_mv(100); // active path when ADEN=1
        assert!(
            ac.compute_aco(true, true, Some(5000)),
            "ADEN=1 ignores ADC mux; AIN1 (100) < AIN0 (2000) → ACO=1"
        );
    }

    #[test]
    fn acis_falling_only_sets_aci_on_high_to_low() {
        let mut ac = AvrAnalogComparator::new();
        // ACIS=10 (falling), enabled.
        ac.io_write(0x50, 0b10);
        ac.set_ain0_mv(2000);
        ac.set_ain1_mv(1000);
        // Seed last_aco=1.
        ac.tick(NO_ACME, NO_ADEN, None);
        assert_eq!(ac.acsr & (1 << 4), 0, "ACI clear after seeding");

        // 1 → 1 (no edge).
        ac.tick(NO_ACME, NO_ADEN, None);
        assert_eq!(ac.acsr & (1 << 4), 0, "no edge → ACI clear");

        // 1 → 0: falling edge.
        ac.set_ain1_mv(3000);
        let fired = ac.tick(NO_ACME, NO_ADEN, None);
        assert!(fired, "falling edge sets ACI");
        assert!(ac.acsr & (1 << 4) != 0);

        // Clear ACI and verify rising is ignored.
        ac.io_write(0x50, 0b10 | (1 << 4)); // ACIS=10, write-1-to-clear ACI
        assert_eq!(ac.acsr & (1 << 4), 0);
        ac.set_ain1_mv(500); // back to ACO=1 (rising)
        let fired = ac.tick(NO_ACME, NO_ADEN, None);
        assert!(!fired, "rising edge ignored when ACIS=falling");
        assert_eq!(ac.acsr & (1 << 4), 0);
    }

    #[test]
    fn acis_rising_only_sets_aci_on_low_to_high() {
        let mut ac = AvrAnalogComparator::new();
        ac.io_write(0x50, 0b11); // ACIS=11 (rising)
        ac.set_ain0_mv(500);
        ac.set_ain1_mv(2000);
        ac.tick(NO_ACME, NO_ADEN, None); // seed last_aco=0
        assert_eq!(ac.acsr & (1 << 4), 0);

        // 0 → 0.
        ac.tick(NO_ACME, NO_ADEN, None);
        assert_eq!(ac.acsr & (1 << 4), 0);

        // 0 → 1: rising edge.
        ac.set_ain0_mv(3000);
        let fired = ac.tick(NO_ACME, NO_ADEN, None);
        assert!(fired);
        assert!(ac.acsr & (1 << 4) != 0);

        // Clear and check falling is ignored.
        ac.io_write(0x50, 0b11 | (1 << 4));
        ac.set_ain0_mv(100);
        let fired = ac.tick(NO_ACME, NO_ADEN, None);
        assert!(!fired);
    }

    #[test]
    fn acis_toggle_sets_aci_on_either_edge() {
        let mut ac = AvrAnalogComparator::new();
        ac.io_write(0x50, 0b00); // ACIS=00 toggle
        ac.set_ain0_mv(500);
        ac.set_ain1_mv(2000); // ACO=0
        ac.tick(NO_ACME, NO_ADEN, None); // seed

        // Rising.
        ac.set_ain0_mv(3000);
        assert!(
            ac.tick(NO_ACME, NO_ADEN, None),
            "rising fires in toggle mode"
        );
        ac.io_write(0x50, 1 << 4); // ACIS=00 toggle, write-1-to-clear ACI

        // Falling.
        ac.set_ain0_mv(100);
        assert!(
            ac.tick(NO_ACME, NO_ADEN, None),
            "falling fires in toggle mode"
        );
    }

    #[test]
    fn acis_reserved_never_fires() {
        let mut ac = AvrAnalogComparator::new();
        ac.io_write(0x50, 0b01); // ACIS=01 (reserved)
        ac.set_ain0_mv(500);
        ac.set_ain1_mv(2000);
        ac.tick(NO_ACME, NO_ADEN, None); // seed
        ac.set_ain0_mv(3000); // would-be rising edge
        assert!(!ac.tick(NO_ACME, NO_ADEN, None));
        ac.set_ain0_mv(100); // would-be falling edge
        assert!(!ac.tick(NO_ACME, NO_ADEN, None));
        assert_eq!(ac.acsr & (1 << 4), 0, "ACI stays clear for reserved ACIS");
    }

    #[test]
    fn aci_write_one_to_clear() {
        let mut ac = enabled_ac();
        ac.acsr |= 1 << 4; // force ACI set
        // Write 0 to ACI bit (with ACIS=00): must NOT clear it.
        ac.io_write(0x50, 0);
        assert!(
            ac.acsr & (1 << 4) != 0,
            "writing 0 to ACI does not clear it"
        );
        // Write 1 to ACI bit: clears it.
        ac.io_write(0x50, 1 << 4);
        assert_eq!(ac.acsr & (1 << 4), 0, "writing 1 to ACI clears it");
    }

    #[test]
    fn aco_bit_is_read_only() {
        let mut ac = enabled_ac();
        // Write attempts to force ACO=1 with no input that would produce it.
        ac.set_ain0_mv(0);
        ac.set_ain1_mv(1000);
        ac.io_write(0x50, 1 << 5); // try to set ACO
        // ACO must reflect the live comparison, not the written value.
        assert_eq!(
            ac.io_read_raw(0x50, NO_ACME, NO_ADEN, None).unwrap() & (1 << 5),
            0,
            "ACO is read-only and reflects the live comparison"
        );
    }

    #[test]
    fn pending_irq_requires_acie_and_aci_and_enabled() {
        let mut ac = AvrAnalogComparator::new();
        // Seed inputs that keep ACO=0 so the first tick does not fire an edge
        // (ACIS=00 toggle would otherwise fire on the initial 0→1 transition).
        ac.io_write(0x50, 1 << 3); // ACIE=1, ACIS=00 toggle, enabled
        ac.set_ain0_mv(500);
        ac.set_ain1_mv(2000);
        ac.tick(NO_ACME, NO_ADEN, None); // last_aco := 0, no edge
        assert_eq!(ac.acsr & (1 << 4), 0, "ACI clear after seeding");
        assert!(!ac.pending_irq(), "no IRQ without an edge");

        // Force a 0→1 toggle.
        ac.set_ain0_mv(3000);
        ac.tick(NO_ACME, NO_ADEN, None);
        assert!(ac.pending_irq(), "IRQ pending after edge with ACIE");

        // Disable interrupts: ACI still latched but no IRQ pending.
        ac.io_write(0x50, 0b00); // clear ACIE, preserve ACI (write 0 to ACI bit)
        assert!(ac.acsr & (1 << 4) != 0, "ACI preserved");
        assert!(!ac.pending_irq(), "no IRQ without ACIE");

        ac.acsr |= 1 << 3; // re-enable ACIE
        assert!(ac.pending_irq());
        ac.clear_irq();
        assert!(!ac.pending_irq());
    }

    #[test]
    fn didr1_masks_to_two_bits() {
        let mut ac = AvrAnalogComparator::new();
        ac.io_write(0x7F, 0xFF);
        assert_eq!(
            ac.io_read_raw(0x7F, NO_ACME, NO_ADEN, None),
            Some(0x03),
            "DIDR1 only bits 0-1"
        );
    }

    #[test]
    fn acic_flag_preserved() {
        let mut ac = AvrAnalogComparator::new();
        ac.io_write(0x50, 1 << 2); // ACIC=1
        assert!(ac.acic_enabled());
        ac.io_write(0x50, 0); // clear
        assert!(!ac.acic_enabled());
    }

    #[test]
    fn vector_number_matches_atmega328p_table() {
        // 1-based vector 24 → 0-based 23.
        assert_eq!(ANALOG_COMP_VECT, 23);
    }

    // === Property-based tests ===
    use proptest::prelude::*;

    proptest! {
        /// ACO equals the strict `pos_mv > neg_mv` comparison whenever the
        /// comparator is enabled, regardless of which side wins. With ACBG=0
        /// and the default ACME/ADEN routing (AIN1), the model is simply
        /// `ain0 > ain1`.
        #[test]
        fn prop_aco_matches_strict_greater(ain0 in 0u32..=5000, ain1 in 0u32..=5000) {
            let mut ac = AvrAnalogComparator::new();
            ac.io_write(0x50, 0); // enabled, ACBG=0, ACIS=00, ACIE=0
            ac.set_ain0_mv(ain0);
            ac.set_ain1_mv(ain1);
            prop_assert_eq!(ac.compute_aco(NO_ACME, NO_ADEN, None), ain0 > ain1);
        }

        /// ACIS=11 (rising) only sets ACI on a 0→1 transition. Drive a fresh
        /// AC through a deterministic sequence: start with ACO=0 (seeded),
        /// then flip to ACO=1.
        #[test]
        fn prop_rising_edge_only_on_low_to_high(
            pos_lo in 0u32..=1000,
            pos_hi in 2000u32..=4000,
            neg in 1001u32..=1999,
        ) {
            let mut ac = AvrAnalogComparator::new();
            ac.io_write(0x50, 0b11); // ACIS=11, enabled
            ac.set_ain0_mv(pos_lo);
            ac.set_ain1_mv(neg);
            ac.tick(NO_ACME, NO_ADEN, None); // seed: ACO=0
            prop_assert_eq!(ac.acsr & (1 << 4), 0);
            // Stay low → no edge.
            ac.tick(NO_ACME, NO_ADEN, None);
            prop_assert_eq!(ac.acsr & (1 << 4), 0);
            // Cross high → rising.
            ac.set_ain0_mv(pos_hi);
            ac.tick(NO_ACME, NO_ADEN, None);
            prop_assert!(ac.acsr & (1 << 4) != 0);
        }
    }
}
