//! ATmega328P ADC (10-bit). ADC0-ADC5 are A0-A5. The 32-lead packages add
//! ADC6 and ADC7, which are analog only.
//!
//! Register addresses (data memory):
//!   ADCL   = 0x78 (result low byte)
//!   ADCH   = 0x79 (result high byte)
//!   ADCSRA = 0x7A (control/status A: ADEN, ADSC, ADATE, ADIF, ADIE, `ADPS[2:0]`)
//!   ADCSRB = 0x7B (control/status B: `ADTS[2:0]` trigger source)
//!   ADMUX  = 0x7C (`REFS[7:6]`, `ADLAR[5]`, `MUX[3:0]`)
//!   DIDR0  = 0x7E (digital input disable)
//!
//! Conversion model (virtual time):
//!   ADC clock = F_CPU / prescaler. Prescaler = 2^ADPS, with ADPS=0/1 → divisor 2.
//!   A normal conversion takes 13 ADC clocks; the first conversion after ADEN is
//!   set takes 25 ADC clocks (extended sample for the analog circuitry warm-up).
//!   The input is sampled 1.5 ADC clocks (13.5 after ADEN) into the conversion, and
//!   the channel and the reference are locked from its start to its end.
//!   Setting ADSC starts a conversion. On completion: result is latched into
//!   ADCL/ADCH, ADIF is set, and ADSC is auto-cleared. If ADIE is set, the ADC
//!   conversion-complete interrupt (ADC_vect) fires.
//!
//! Atomic 10-bit read:
//!   When ADCL is read, the ADCH update is locked until ADCH has been read, so
//!   a low-then-high read sequence observes a consistent 10-bit sample even if a
//!   new conversion completes in between. This mirrors the AVR data register
//!   access guard.

/// ADC conversion-complete interrupt vector (0-indexed). PC = 21 * 2 = 0x2A (word).
pub const ADC_VECT: u32 = 21;

// ADCSRA bit positions
const ADEN: u8 = 7; // ADC Enable
const ADSC: u8 = 6; // ADC Start Conversion
const ADATE: u8 = 5; // ADC Auto Trigger Enable
const ADIF: u8 = 4; // ADC Interrupt Flag
const ADIE: u8 = 3; // ADC Interrupt Enable
const ADPS_MASK: u8 = 0x07; // ADPS[2:0] prescaler select

// ADCSRB bit positions
const ADTS_MASK: u8 = 0x07; // ADTS[2:0] auto-trigger source select
/// ADTS=0b000 selects Free Running Mode (auto-trigger on conversion complete).
const ADTS_FREE_RUNNING: u8 = 0;

// ADMUX bit positions
const ADLAR: u8 = 5; // ADC Left Adjust Result
const MUX_MASK: u8 = 0x0F; // MUX[3:0] channel select

/// ADC clock prescaler divisor for each ADPS value.
/// ADPS 0 and 1 both select a division factor of 2.
const ADC_PRESCALER: [u32; 8] = [2, 2, 4, 8, 16, 32, 64, 128];

/// Cycles for a normal conversion (in ADC clocks).
const NORMAL_CONVERSION_ADC_CLOCKS: u32 = 13;
/// Cycles for the first conversion after the ADC is enabled (in ADC clocks).
const FIRST_CONVERSION_ADC_CLOCKS: u32 = 25;
/// Every conversion ends 11.5 ADC clocks after sample and hold (table 24-1).
const HALF_CLOCKS_AFTER_SAMPLE: u32 = 23;

/// The output of the temperature sensor at 25 °C (table 24-2).
const TEMPERATURE_MV: u32 = 314;

/// ATmega328P ADC peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrAdc {
    pub(crate) mux_erratum: bool,
    disconnected: bool,
    pub(crate) warned_disconnect: bool,
    /// ADMUX: REFS[7:6], ADLAR[5], MUX[3:0]
    admux: u8,
    /// ADCSRA: ADEN, ADSC, ADATE, ADIF, ADIE, ADPS[2:0]
    adcsra: u8,
    /// ADCSRB: ADTS[2:0]
    adcsrb: u8,
    /// DIDR0: digital input disable (bits 0-5)
    didr0: u8,
    /// Latched 10-bit conversion result (right-justified, 0..=1023).
    result: u16,
    /// Injected per-channel input samples (raw 10-bit, 0..=1023) for ADC0-ADC7.
    channel_inputs: [u16; 8],
    /// Injected per-channel input voltages in millivolts for ADC0-ADC7.
    /// Tracked separately from `channel_inputs` so the Analog Comparator's
    /// ACME → ADC-mux negative-input routing (which is analog, not the digital
    /// 10-bit conversion result) can observe the same physical voltage that the
    /// testbench injected, regardless of whether the ADC has actually converted
    /// it. `set_channel_voltage_mv` keeps the two views consistent; tests that
    /// only exercise the AC's ACME path may use `inject_channel_mv` to set the
    /// mV without forcing a particular reference voltage.
    channel_inputs_mv: [u32; 8],
    /// Channels that convert `channel_inputs_mv` instead of a raw code.
    voltage_channels: u8,
    /// The voltage that an external source holds the AREF pin at.
    aref_mv: Option<u32>,
    /// AVCC, which the REFS bits connect to the ADC and to the AREF pin.
    avcc_mv: u32,
    warned_reference: bool,
    /// The REFS and MUX bits of the conversion in progress.
    locked: u8,
    /// System-clock countdown until the in-progress conversion completes.
    /// 0 means no conversion in progress.
    convert_countdown: u32,
    /// Whether the first conversion after enable has happened.
    first_done: bool,
    trigger_high: bool,
    sample_at: u32,
    /// The countdown at which the conversion takes over REFS and MUX.
    lock_at: u32,
    /// The prescaler counter, which runs while ADEN is set.
    prescaler_count: u32,
    /// PRADC stops the module.
    stopped: bool,
    held: Option<u16>,
    /// Atomic-read lock: high byte of `result` latched when ADCL was read,
    /// preventing ADCH update until ADCH is read.
    read_high_latch: Option<u16>,
}

impl Default for AvrAdc {
    fn default() -> Self {
        Self::new()
    }
}

impl AvrAdc {
    pub fn reset(&mut self) {
        *self = Self {
            channel_inputs: self.channel_inputs,
            mux_erratum: self.mux_erratum,
            warned_disconnect: self.warned_disconnect,
            channel_inputs_mv: self.channel_inputs_mv,
            voltage_channels: self.voltage_channels,
            aref_mv: self.aref_mv,
            avcc_mv: self.avcc_mv,
            warned_reference: self.warned_reference,
            ..Self::new()
        };
    }
    /// Include sample-and-hold so bulk advances cannot skip it.
    pub fn next_event_in(&self) -> u64 {
        if self.convert_countdown == 0 {
            u64::MAX
        } else if self.adcsra & (1 << ADEN) == 0 {
            1
        }
        // aborts on the next tick
        else {
            u64::from(self.convert_countdown - self.sample_at.max(self.lock_at))
        }
    }
    /// True when clocking cannot change this peripheral.
    pub fn tick_idle(&self) -> bool {
        self.convert_countdown == 0
    }

    /// First completion that could raise an interrupt. Both window and slow-path accesses
    /// bring the ADC up to the access cycle before observing masked completions.
    pub fn next_irq_event_in(&self) -> u64 {
        if self.adcsra & (1 << ADIE) == 0 || self.convert_countdown == 0 {
            u64::MAX
        } else if self.adcsra & (1 << ADEN) == 0 {
            1
        } else {
            u64::from(self.convert_countdown)
        }
    }

    /// Advance exactly `n` clocks, OR-ing completion events.
    pub fn advance(&mut self, mut n: u64) -> bool {
        self.idle(n);
        if n < self.next_event_in() && self.convert_countdown != 0 {
            self.convert_countdown -= n as u32;
            return false;
        }
        let mut event = false;
        while n > 0 && !self.tick_idle() {
            // Skip only clocks that decrement the countdown. Use the reference
            // tick for completion/abort, including free-running restart and
            // sampling, without duplicating its register or latch semantics.
            let quiet = n.min(self.next_event_in() - 1);
            self.convert_countdown -= quiet as u32;
            n -= quiet;
            if n > 0 {
                event |= self.tick_conversion();
                n -= 1;
            }
        }
        event
    }

    pub fn new() -> Self {
        Self {
            admux: 0,
            mux_erratum: false,
            disconnected: false,
            warned_disconnect: false,
            adcsra: 0,
            adcsrb: 0,
            didr0: 0,
            result: 0,
            channel_inputs: [0; 8],
            channel_inputs_mv: [0; 8],
            voltage_channels: 0,
            aref_mv: None,
            avcc_mv: crate::system::supply::VCC_MV,
            warned_reference: false,
            locked: 0,
            convert_countdown: 0,
            first_done: false,
            trigger_high: false,
            sample_at: 0,
            lock_at: 0,
            prescaler_count: 0,
            stopped: false,
            held: None,
            read_high_latch: None,
        }
    }

    /// Inject a raw 10-bit (0..=1023) sample for a channel (ADC0-ADC7).
    /// Values above 1023 are saturated. Channels >= 8 are ignored.
    pub fn set_channel_raw(&mut self, channel: usize, raw: u16) {
        if channel < 8 {
            self.channel_inputs[channel] = raw.min(1023);
            self.voltage_channels &= !(1 << channel);
        }
    }

    /// Inject an input voltage for a channel using a given reference voltage.
    /// Computes the ideal 10-bit code `round(vin / vref * 1024)`, saturated to
    /// 0..=1023. Deterministic integer math (millivolts) is used to avoid float
    /// nondeterminism: `code = vin_mv * 1024 / vref_mv`.
    ///
    /// The raw mV is also recorded so the Analog Comparator's ACME path can read
    /// back the physical voltage on the selected ADMUX channel.
    pub fn set_channel_voltage_mv(&mut self, channel: usize, vin_mv: u32, vref_mv: u32) {
        if vref_mv == 0 {
            return;
        }
        let code = (vin_mv as u64 * 1024 / vref_mv as u64).min(1023) as u16;
        self.set_channel_raw(channel, code);
        if channel < 8 {
            self.channel_inputs_mv[channel] = vin_mv;
        }
    }

    /// Inject only the physical input voltage (mV) for a channel without
    /// touching the digital 10-bit code. Used when the Analog Comparator's ACME
    /// negative-input routing is under test and no specific ADC reference is in
    /// play. Channels >= 8 are ignored.
    pub fn inject_channel_mv(&mut self, channel: usize, mv: u32) {
        if channel < 8 {
            self.channel_inputs_mv[channel] = mv;
        }
    }

    /// Drive a channel with a voltage (mV) whose conversion follows the
    /// reference that the firmware selects. Channels >= 8 are ignored.
    pub fn set_channel_input_mv(&mut self, channel: usize, mv: u32) {
        if channel < 8 {
            self.channel_inputs_mv[channel] = mv;
            self.voltage_channels |= 1 << channel;
        }
    }

    /// Count clocks while no conversion runs.
    #[inline(always)]
    /// The prescaler runs while the ADC is enabled.
    pub(crate) fn idle(&mut self, n: u64) {
        if self.adcsra & (1 << ADEN) != 0 {
            self.prescaler_count = self.prescaler_count.wrapping_add(n as u32);
        }
    }

    pub(crate) fn set_powered(&mut self, on: bool) {
        self.stopped = !on;
    }

    pub(crate) fn didr0(&self) -> u8 {
        self.didr0
    }

    /// Connects a voltage source to the AREF pin.
    pub fn set_aref_mv(&mut self, mv: Option<u32>) {
        self.aref_mv = mv;
    }

    pub(crate) fn set_avcc_mv(&mut self, mv: u32) {
        self.avcc_mv = mv;
    }

    /// VREF, which is the voltage of the AREF pin (section 24.5.2).
    fn reference_mv(&self, refs: u8) -> u32 {
        // A source on the pin overrides the switch to AVCC and the reference amplifier.
        self.aref_mv.unwrap_or(match refs >> 6 {
            // Only the capacitor of the board is left on the pin.
            0 => 0,
            3 => crate::analog_comparator::BANDGAP_MV,
            _ => self.avcc_mv,
        })
    }

    /// The input that conversions use while the ADC is enabled.
    pub(crate) fn converting_channel(&self) -> Option<u8> {
        (self.adcsra & (1 << ADEN) != 0).then_some(self.admux & MUX_MASK)
    }

    /// Physical input voltage (mV) currently selected by `ADMUX.MUX[3:0]`. For
    /// ADC0-ADC7 the value comes from the injected per-channel mV. The internal
    /// 1.1V bandgap (0b1110) and GND (0b1111) sources resolve to fixed values.
    /// Other reserved encodings (e.g. the temperature sensor 0b1000) currently
    /// return `None` — the Analog Comparator routes AIN1 in that case.
    pub fn selected_channel_mv(&self) -> Option<u32> {
        if self.disconnected {
            return Some(0);
        }
        let mux = self.admux & MUX_MASK;
        match mux {
            0..=7 => Some(self.channel_inputs_mv[mux as usize]),
            0b1110 => Some(crate::analog_comparator::BANDGAP_MV),
            0b1111 => Some(0),
            _ => None,
        }
    }

    /// Whether ADCSRB.ACME (bit 6) is set. Consumed by the Analog Comparator to
    /// decide whether its negative input comes from the ADC mux instead of AIN1.
    pub fn acme(&self) -> bool {
        self.adcsrb & (1 << 6) != 0 && !self.stopped
    }

    /// Whether ADCSRA.ADEN (bit 7) is set. Consumed by the Analog Comparator:
    /// per datasheet, the ACME→ADC-mux routing only applies when ADEN=0.
    pub fn aden(&self) -> bool {
        self.adcsra & (1 << ADEN) != 0
    }

    /// Currently selected channel index from `MUX[3:0]`. Returns None for the
    /// non-pin sources (temperature 0b1000, 1.1V bandgap 0b1110, GND 0b1111).
    pub fn selected_channel(&self) -> Option<usize> {
        let mux = (self.admux & MUX_MASK) as usize;
        if mux < 8 { Some(mux) } else { None }
    }

    /// Compute the raw 10-bit sample for the selected source.
    fn sample(&mut self) -> u16 {
        if self.disconnected {
            return 0;
        }
        let reference = self.reference_mv(self.locked);
        self.warn_reference(reference);
        let code = |mv: u32| match reference {
            0 if mv == 0 => 0,
            0 => 1023,
            reference => (u64::from(mv) * 1024 / u64::from(reference)).min(1023) as u16,
        };
        let mux = self.locked & MUX_MASK;
        match mux {
            0..=7 if self.voltage_channels >> mux & 1 != 0 => {
                code(self.channel_inputs_mv[mux as usize])
            }
            0..=7 => self.channel_inputs[mux as usize],
            0b1000 => code(TEMPERATURE_MV),
            0b1110 => code(crate::analog_comparator::BANDGAP_MV),
            // GND and the reserved selections.
            _ => 0,
        }
    }

    fn warn_reference(&mut self, reference: u32) {
        if self.warned_reference {
            return;
        }
        if reference == 0 {
            eprintln!(
                "warning: the ADC uses the AREF pin (REFS = 0), but no voltage is connected to it. Every input above 0 V converts to 1023"
            );
        } else if self.aref_mv.is_some() && self.locked >> 6 != 0 {
            eprintln!(
                "warning: ADMUX connects an internal reference to the AREF pin, which has an external voltage. This can damage the chip"
            );
        } else {
            return;
        }
        self.warned_reference = true;
    }

    /// Current ADC clock prescaler divisor.
    fn prescaler(&self) -> u32 {
        ADC_PRESCALER[(self.adcsra & ADPS_MASK) as usize]
    }

    /// Whether a conversion is currently in progress.
    pub fn is_converting(&self) -> bool {
        self.convert_countdown > 0
    }

    pub(crate) fn sleep_trigger(&mut self) {
        if self.aden() && !self.is_converting() {
            self.adcsra |= 1 << ADSC;
            self.start_conversion(self.until_adc_clock());
        }
    }

    pub(crate) fn source(&self) -> u8 {
        if self.adcsra & 0xa0 == 0xa0 {
            self.adcsrb & ADTS_MASK
        } else {
            0
        }
    }
    pub(crate) fn observe_trigger(&mut self, high: bool) {
        if high && !self.trigger_high && !self.is_converting() {
            self.adcsra |= 1 << ADSC;
            // The trigger resets the prescaler after three clocks of synchronization.
            self.prescaler_count = 3u32.wrapping_neg();
            self.start_conversion(3 + self.prescaler() / 2);
        }
        self.trigger_high = high;
    }

    /// System clocks until the following rising edge of the ADC clock.
    fn until_adc_clock(&self) -> u32 {
        let period = self.prescaler();
        let phase = self.prescaler_count % period;
        let rise = period / 2;
        if phase < rise {
            rise - phase
        } else {
            period + rise - phase
        }
    }

    /// Start a conversion after `delay` system clocks (section 24.4).
    fn start_conversion(&mut self, delay: u32) {
        let adc_clocks = if self.first_done {
            NORMAL_CONVERSION_ADC_CLOCKS
        } else {
            FIRST_CONVERSION_ADC_CLOCKS
        };
        let period = self.prescaler();
        self.convert_countdown = delay + adc_clocks * period;
        self.sample_at = HALF_CLOCKS_AFTER_SAMPLE * (period / 2);
        // The first conversion initializes the analog circuitry before it selects the input.
        self.lock_at = NORMAL_CONVERSION_ADC_CLOCKS * period;
        if self.convert_countdown == self.lock_at {
            self.lock_inputs();
        }
    }

    fn lock_inputs(&mut self) {
        self.locked = self.admux;
        self.lock_at = 0;
    }

    /// Advance the ADC by one system clock cycle.
    /// Returns true if a conversion completed on this tick.
    pub fn tick(&mut self) -> bool {
        self.idle(1);
        self.tick_conversion()
    }

    fn tick_conversion(&mut self) -> bool {
        if self.adcsra & (1 << ADEN) == 0 {
            // ADC disabled: abort any in-progress conversion.
            self.convert_countdown = 0;
            return false;
        }
        if self.convert_countdown == 0 {
            return false;
        }
        self.convert_countdown -= 1;
        if self.convert_countdown == self.lock_at {
            self.lock_inputs();
        }
        if self.convert_countdown == self.sample_at && self.sample_at != 0 {
            self.held = Some(self.sample());
            self.sample_at = 0;
        }
        if self.convert_countdown == 0 {
            // A conversion that ends between the reads of ADCL and ADCH is lost (section 24.2).
            if let Some(held) = self.held.take()
                && self.read_high_latch.is_none()
            {
                self.result = held;
            }
            self.first_done = true;
            self.adcsra |= 1 << ADIF; // set interrupt flag
            self.adcsra &= !(1 << ADSC); // auto-clear start bit
            // Auto-trigger: in Free Running Mode (ADATE=1 && ADTS=0), the
            // completion of one conversion immediately starts the next.
            if self.adcsra & (1 << ADATE) != 0 && (self.adcsrb & ADTS_MASK) == ADTS_FREE_RUNNING {
                self.adcsra |= 1 << ADSC;
                self.start_conversion(0);
            }
            true
        } else {
            false
        }
    }

    /// Check if an ADC conversion-complete interrupt is pending (ADIF && ADIE).
    pub fn pending_irq(&self) -> bool {
        self.adcsra & (1 << ADIF) != 0 && self.adcsra & (1 << ADIE) != 0
    }

    /// Clear the ADC interrupt flag (called on interrupt entry).
    pub fn clear_irq(&mut self) {
        self.adcsra &= !(1 << ADIF);
    }

    /// Compute the ADCL/ADCH register pair from a 10-bit result, honoring ADLAR.
    /// Right-adjusted (ADLAR=0): ADCH = bits[9:8], ADCL = bits[7:0].
    /// Left-adjusted (ADLAR=1): ADCH = bits[9:2], ADCL = bits[1:0] << 6.
    fn result_bytes(&self, value: u16) -> (u8, u8) {
        if self.admux & (1 << ADLAR) != 0 {
            let adch = (value >> 2) as u8;
            let adcl = ((value & 0x03) << 6) as u8;
            (adcl, adch)
        } else {
            let adcl = (value & 0xFF) as u8;
            let adch = ((value >> 8) & 0x03) as u8;
            (adcl, adch)
        }
    }

    /// The 10-bit result value an ADCL/ADCH read currently observes.
    /// Honors the atomic-read latch (returns the latched value if armed).
    pub fn observable_result(&self) -> u16 {
        self.read_high_latch.unwrap_or(self.result)
    }

    /// Read-only register read without side effects (for system sync snapshots).
    /// Does not arm the ADCL/ADCH atomic-read latch.
    pub fn io_read_raw(&self, addr: u32) -> Option<u8> {
        let value = self.read_high_latch.unwrap_or(self.result);
        let (adcl, adch) = self.result_bytes(value);
        match addr {
            0x78 => Some(adcl),
            0x79 => Some(adch),
            0x7A => Some(self.adcsra),
            0x7B => Some(self.adcsrb),
            0x7C => Some(self.admux),
            0x7E => Some(self.didr0),
            _ => None,
        }
    }

    /// Arm the atomic-read latch with an explicit 10-bit value.
    ///
    /// Used by the system bus sync to latch the result *as observed at bus-read
    /// time*. The CPU reads ADCL from a pre-execution snapshot, but the ADC may
    /// tick (and complete a new conversion) before the latch is armed during
    /// post-execution sync. Arming with the snapshot value (rather than the
    /// possibly-newer `self.result`) guarantees a subsequent ADCH read returns
    /// the high byte of the *same* conversion the low byte came from.
    pub fn arm_read_latch(&mut self, value: u16) {
        // Honor an already-armed latch: re-arming with a stale value would
        // break a multi-step ADCL/ADCH atomic sequence.
        if self.read_high_latch.is_none() {
            self.read_high_latch = Some(value);
            self.result = value;
        }
    }

    /// Release the atomic-read latch (called when ADCH is read).
    pub fn release_read_latch(&mut self) {
        self.read_high_latch = None;
    }

    /// Handle an I/O register read with side effects.
    ///
    /// Reading ADCL latches the current high byte so a subsequent ADCH read
    /// observes the same 10-bit sample. Reading ADCH releases the latch.
    pub fn io_read(&mut self, addr: u32) -> Option<u8> {
        match addr {
            0x78 => {
                // ADCL: latch the full result for atomic high-byte read.
                let value = self.read_high_latch.unwrap_or(self.result);
                self.read_high_latch = Some(value);
                let (adcl, _) = self.result_bytes(value);
                Some(adcl)
            }
            0x79 => {
                // ADCH: return latched (or live) high byte, then release latch.
                let value = self.read_high_latch.take().unwrap_or(self.result);
                let (_, adch) = self.result_bytes(value);
                Some(adch)
            }
            0x7A => Some(self.adcsra),
            0x7B => Some(self.adcsrb),
            0x7C => Some(self.admux),
            0x7E => Some(self.didr0),
            _ => None,
        }
    }

    /// Handle an I/O register write. Returns true if the address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            // ADCL/ADCH are read-only.
            0x78 | 0x79 => true,
            0x7A => {
                // ADIF is write-1-to-clear; ADSC triggers a conversion.
                let was_converting = self.is_converting();
                // Preserve ADIF unless a 1 is written to it.
                let old_adif = self.adcsra & (1 << ADIF);
                let mut new = value;
                if value & (1 << ADIF) == 0 {
                    // Keep the existing ADIF (write of 0 does not clear it).
                    new = (new & !(1 << ADIF)) | old_adif;
                } else {
                    new &= !(1 << ADIF);
                }
                // On real hardware ADSC stays set for the whole conversion and is
                // auto-cleared only on completion. While a conversion is in
                // progress, a write of ADSC=0 must not clear it (Arduino's
                // analogRead polls ADSC for completion). Preserve ADSC here, but
                // only while ADEN stays set: clearing ADEN aborts the conversion
                // (handled below), in which case ADSC follows the written value.
                if was_converting && (new & (1 << ADEN) != 0) {
                    new |= 1 << ADSC;
                }
                let aden_now = new & (1 << ADEN) != 0;
                let aden_before = self.adcsra & (1 << ADEN) != 0;
                self.adcsra = new;
                if self.source() == 0 {
                    self.trigger_high = false;
                }

                // Disabling ADC resets the first-conversion state.
                if !aden_now {
                    self.convert_countdown = 0;
                    self.sample_at = 0;
                    self.lock_at = 0;
                    self.held = None;
                    self.first_done = false;
                    return true;
                }
                // Re-enabling after disable: next conversion is an extended one.
                if aden_now && !aden_before {
                    self.first_done = false;
                    self.prescaler_count = 0;
                }
                // Start a conversion if ADSC is set and none is in progress.
                if new & (1 << ADSC) != 0 && !was_converting {
                    self.start_conversion(self.until_adc_clock());
                }
                true
            }
            0x7B => {
                if value & 64 == 0 {
                    self.disconnected = false;
                } else if self.mux_erratum && !self.acme() && self.admux & 8 != 0 {
                    self.disconnected = true;
                    if !self.warned_disconnect {
                        eprintln!(
                            "warning: ATMEGA328P-ACME-MUX: disconnected mux treated as 0 mV until ACME clears"
                        );
                        self.warned_disconnect = true;
                    }
                }
                self.adcsrb = value & 0x47;
                if self.source() == 0 {
                    self.trigger_high = false;
                }
                true
            }
            0x7C => {
                self.admux = value & 0xef;
                true
            }
            0x7E => {
                self.didr0 = value & 0x3F; // only bits 0-5 are valid
                true
            }
            _ => false,
        }
    }
}

impl mimop::state::RestoreState for AvrAdc {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.sample_at.max(self.lock_at) != 0
            && self.sample_at.max(self.lock_at) >= self.convert_countdown
        {
            return Err(mimop::state::StateError::InvalidState(
                "ADC sample time".into(),
            ));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(64))]
        #[test]
        fn bulk_interleaved_register_accesses(
            ops in proptest::collection::vec((0u8..8, proptest::prelude::any::<u8>(), 0u64..4000), 1..40)
        ) {
            let mut bulk = AvrAdc::new();
            let mut slow = bulk.clone();
            for (op, value, n) in ops {
                for adc in [&mut bulk, &mut slow] {
                    match op {
                        0 => { adc.io_write(0x7a, value); }
                        1 => { adc.io_write(0x7a, 0xc0 | value); }
                        2 => { adc.io_write(0x7b, value); }
                        3 => { adc.io_write(0x7c, value); }
                        4 => { adc.io_read(0x78); }
                        5 => { adc.io_read(0x79); }
                        6 => adc.set_channel_raw(0, u16::from(value) * 4),
                        _ => adc.clear_irq(),
                    }
                }
                let got = bulk.advance(n);
                let mut expected = false;
                for _ in 0..n { expected |= slow.tick(); }
                proptest::prop_assert_eq!(got, expected);
                proptest::prop_assert_eq!(format!("{bulk:?}"), format!("{slow:?}"));
            }
        }
    }

    #[test]
    fn bulk_conversion_boundaries_match_ticks() {
        for adps in 0..8 {
            for mode in [0, 0x08, 0x20, 0x28] {
                let mut bulk = AvrAdc::new();
                bulk.io_write(0x7a, 0xc0 | mode | adps);
                let mut slow = bulk.clone();
                for n in [0, 1, 48, 1, 1, 25, 26, 3200, 10000] {
                    bulk.set_channel_raw(0, n as u16);
                    slow.set_channel_raw(0, n as u16);
                    bulk.io_read(0x78);
                    slow.io_read(0x78);
                    let bound = bulk.next_event_in();
                    let got = bulk.advance(n);
                    let mut expected = false;
                    for _ in 0..n {
                        expected |= slow.tick();
                    }
                    assert_eq!(got, expected);
                    if n < bound {
                        assert!(!got);
                    }
                    assert_eq!(format!("{bulk:?}"), format!("{slow:?}"));
                    bulk.io_read(0x79);
                    slow.io_read(0x79);
                    bulk.clear_irq();
                    slow.clear_irq();
                }
            }
        }
    }

    /// Helper: enable ADC with the given prescaler ADPS value.
    fn enabled_adc(adps: u8) -> AvrAdc {
        let mut adc = AvrAdc::new();
        adc.io_write(0x7A, (1 << ADEN) | (adps & ADPS_MASK));
        adc
    }

    /// Run `tick()` until conversion completes, returning the cycle count.
    /// Panics if it does not complete within `max` cycles.
    fn run_until_done(adc: &mut AvrAdc, max: u32) -> u32 {
        for cycles in 1..=max {
            if adc.tick() {
                return cycles;
            }
        }
        panic!("conversion did not complete within {} cycles", max);
    }

    #[test]
    fn disabled_by_default() {
        let mut adc = AvrAdc::new();
        adc.io_write(0x7C, 0x00); // MUX = ADC0
        adc.io_write(0x7A, 1 << ADSC); // ADSC without ADEN
        assert!(!adc.is_converting(), "no conversion without ADEN");
        assert!(!adc.tick());
    }

    #[test]
    fn raw_injection_right_adjusted() {
        // Inject channel 0 = 0x2AB (683), expect ADCL=0xAB, ADCH=0x02.
        let mut adc = enabled_adc(7); // /128
        adc.set_channel_raw(0, 0x2AB);
        adc.io_write(0x7C, 0x00); // MUX = ADC0, ADLAR = 0 (right)
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(adc.io_read(0x78), Some(0xAB), "ADCL");
        assert_eq!(adc.io_read(0x79), Some(0x02), "ADCH");
    }

    #[test]
    fn left_adjusted_result() {
        // value 0x2AB = 0b10_1010_1011. Left-adjusted:
        //   ADCH = value>>2 = 0b1010_1010 = 0xAA
        //   ADCL = (value & 3) << 6 = 0b11 << 6 = 0xC0
        let mut adc = enabled_adc(7);
        adc.set_channel_raw(0, 0x2AB);
        adc.io_write(0x7C, 1 << ADLAR); // ADLAR=1, MUX=ADC0
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(adc.io_read(0x78), Some(0xC0), "ADCL left-adjusted");
        assert_eq!(adc.io_read(0x79), Some(0xAA), "ADCH left-adjusted");
    }

    #[test]
    fn voltage_to_code() {
        // 2.5V on a 5V reference → 512.
        let mut adc = AvrAdc::new();
        adc.set_channel_voltage_mv(3, 2500, 5000);
        // Directly check via a conversion.
        adc.io_write(0x7C, 0x03); // MUX = ADC3
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        // 512 = 0x200 → ADCL=0x00, ADCH=0x02
        assert_eq!(adc.io_read(0x78), Some(0x00));
        assert_eq!(adc.io_read(0x79), Some(0x02));
    }

    #[test]
    fn injected_voltage_uses_firmware_selected_reference() {
        let mut adc = AvrAdc::new();
        adc.set_channel_input_mv(0, 1100);
        adc.io_write(0x7C, 0x40);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(adc.observable_result(), 225);
        adc.io_write(0x7C, 0xC0);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 14 * 128);
        assert_eq!(adc.observable_result(), 1023);
    }

    #[test]
    fn first_conversion_takes_25_adc_clocks() {
        // The prescaler starts with ADEN, and the conversion at the next rising edge of its output.
        let mut adc = enabled_adc(2); // /4
        adc.set_channel_raw(0, 100);
        adc.io_write(0x7C, 0x00);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 2);
        let cycles = run_until_done(&mut adc, 1000);
        assert_eq!(cycles, 2 + 25 * 4);
    }

    #[test]
    fn second_conversion_takes_13_adc_clocks() {
        let mut adc = enabled_adc(2); // /4
        adc.set_channel_raw(0, 100);
        adc.io_write(0x7C, 0x00);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 2);
        run_until_done(&mut adc, 1000); // first

        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 2);
        let cycles = run_until_done(&mut adc, 1000);
        assert_eq!(cycles, 4 + 13 * 4, "started just after an edge");
    }

    #[test]
    fn prescaler_affects_conversion_time() {
        // /8 should take twice as long as /4 for the same conversion length.
        let mut a4 = enabled_adc(2); // /4
        a4.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 2);
        let t4 = run_until_done(&mut a4, 10000);

        let mut a8 = enabled_adc(3); // /8
        a8.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 3);
        let t8 = run_until_done(&mut a8, 10000);

        assert_eq!(t8, t4 * 2, "/8 conversion is 2x /4 conversion time");
    }

    #[test]
    fn adsc_auto_clears_on_completion() {
        let mut adc = enabled_adc(7);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        assert!(adc.io_read(0x7A).unwrap() & (1 << ADSC) != 0, "ADSC set");
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(
            adc.io_read(0x7A).unwrap() & (1 << ADSC),
            0,
            "ADSC auto-clears on completion"
        );
    }

    #[test]
    fn adif_set_on_completion() {
        let mut adc = enabled_adc(7);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        assert_eq!(adc.io_read(0x7A).unwrap() & (1 << ADIF), 0, "ADIF clear");
        run_until_done(&mut adc, 26 * 128);
        assert!(adc.io_read(0x7A).unwrap() & (1 << ADIF) != 0, "ADIF set");
    }

    #[test]
    fn adif_write_1_to_clear() {
        let mut adc = enabled_adc(7);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert!(adc.io_read(0x7A).unwrap() & (1 << ADIF) != 0);
        // Write 1 to ADIF to clear it (keep ADEN, drop ADSC).
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADIF) | 7);
        assert_eq!(
            adc.io_read(0x7A).unwrap() & (1 << ADIF),
            0,
            "ADIF cleared by write-1"
        );
    }

    #[test]
    fn adif_not_cleared_by_write_0() {
        let mut adc = enabled_adc(7);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert!(adc.io_read(0x7A).unwrap() & (1 << ADIF) != 0);
        // Write without ADIF bit: should NOT clear it.
        adc.io_write(0x7A, (1 << ADEN) | 7);
        assert!(
            adc.io_read(0x7A).unwrap() & (1 << ADIF) != 0,
            "ADIF preserved when writing 0"
        );
    }

    #[test]
    fn interrupt_pending_when_adie_and_adif() {
        let mut adc = enabled_adc(7);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | (1 << ADIE) | 7);
        assert!(!adc.pending_irq(), "no IRQ before completion");
        run_until_done(&mut adc, 26 * 128);
        assert!(adc.pending_irq(), "IRQ pending after completion");
        adc.clear_irq();
        assert!(!adc.pending_irq(), "IRQ cleared");
    }

    #[test]
    fn interrupt_not_pending_without_adie() {
        let mut adc = enabled_adc(7);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7); // ADIE not set
        run_until_done(&mut adc, 26 * 128);
        assert!(!adc.pending_irq(), "no IRQ without ADIE");
    }

    #[test]
    fn atomic_read_locks_adch_until_read() {
        // A conversion that completes between the reads of ADCL and ADCH is lost
        // (section 24.2).
        let mut adc = enabled_adc(7);
        adc.set_channel_raw(0, 0x100); // 256 → ADCH=0x01, ADCL=0x00
        adc.io_write(0x7C, 0x00);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);

        let low = adc.io_read(0x78).unwrap();
        assert_eq!(low, 0x00, "ADCL of 0x100");

        // A new conversion with a different sample completes before ADCH read.
        adc.set_channel_raw(0, 0x2FF); // 767
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);

        let high = adc.io_read(0x79).unwrap();
        assert_eq!(high, 0x01, "ADCH stays latched to first sample (0x100)");

        assert_eq!(adc.observable_result(), 0x100);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(adc.io_read(0x78), Some(0xFF));
    }

    #[test]
    fn adsc_held_during_conversion_when_writing_adsc_zero() {
        // Real hardware keeps ADSC=1 until the conversion completes. Arduino's
        // analogRead() polls ADSC to detect completion, so a write that clears
        // ADIF (ADSC bit = 0) mid-conversion must NOT make ADSC read back as 0.
        let mut adc = enabled_adc(7); // /128
        adc.set_channel_raw(0, 0x100);
        adc.io_write(0x7C, 0x00);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        assert!(adc.is_converting());
        assert!(adc.io_read(0x7A).unwrap() & (1 << ADSC) != 0, "ADSC set");

        for _ in 0..100 {
            assert!(!adc.tick(), "conversion not done yet");
        }
        assert!(adc.is_converting());

        // Mid-conversion write with ADSC=0 (e.g. clearing some other bit / ADIF).
        // ADSC must remain set because the conversion is still in progress.
        adc.io_write(0x7A, (1 << ADEN) | 7); // ADSC bit = 0
        assert!(
            adc.io_read(0x7A).unwrap() & (1 << ADSC) != 0,
            "ADSC held high while conversion in progress"
        );
        assert!(adc.is_converting(), "conversion still running");

        // The conversion must still complete and auto-clear ADSC.
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(
            adc.io_read(0x7A).unwrap() & (1 << ADSC),
            0,
            "ADSC auto-clears on completion"
        );
    }

    #[test]
    fn adsc_zero_write_does_not_abort_or_restart_conversion() {
        // Writing ADSC=0 mid-conversion must neither abort the conversion nor
        // restart its timing. Verify the conversion completes at its original
        // deadline despite an intervening ADSC=0 write.
        let mut adc = enabled_adc(2); // /4, first conversion = 25*4 = 100 cycles
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 2);
        // Tick 40 cycles, then write ADSC=0.
        for _ in 0..40 {
            assert!(!adc.tick());
        }
        adc.io_write(0x7A, (1 << ADEN) | 2); // ADSC=0 mid-conversion
        // Remaining 60 cycles should complete the original conversion.
        let remaining = run_until_done(&mut adc, 200);
        assert_eq!(remaining, 62, "conversion completes at original deadline");
    }

    #[test]
    fn special_source_gnd_reads_zero() {
        let mut adc = enabled_adc(7);
        adc.io_write(0x7C, 0x0F); // MUX = 0b1111 → GND
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(adc.io_read(0x78), Some(0x00));
        assert_eq!(adc.io_read(0x79), Some(0x00));
    }

    #[test]
    fn channel_selection_via_mux() {
        let mut adc = enabled_adc(7);
        adc.set_channel_raw(2, 500);
        adc.set_channel_raw(5, 800);
        // Convert ADC2.
        adc.io_write(0x7C, 0x02);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(adc.result, 500);
        // Switch to ADC5 and convert again.
        adc.io_write(0x7C, 0x05);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        run_until_done(&mut adc, 26 * 128);
        assert_eq!(adc.result, 800);
    }

    #[test]
    fn disabling_aborts_conversion() {
        let mut adc = enabled_adc(7);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
        assert!(adc.is_converting());
        // Clear ADEN mid-conversion.
        adc.io_write(0x7A, 0x07);
        assert!(!adc.is_converting(), "conversion aborted on disable");
        assert!(!adc.tick());
    }

    #[test]
    fn didr0_masks_to_six_bits() {
        let mut adc = AvrAdc::new();
        adc.io_write(0x7E, 0xFF);
        assert_eq!(adc.io_read(0x7E), Some(0x3F), "DIDR0 only bits 0-5");
    }

    // === ADATE auto-trigger (Free Running Mode) ===

    /// Tick `adc` for `n` cycles, counting how many conversions completed.
    fn tick_and_count(adc: &mut AvrAdc, n: u32) -> u32 {
        let mut completions = 0;
        for _ in 0..n {
            if adc.tick() {
                completions += 1;
            }
        }
        completions
    }

    #[test]
    fn adate_free_running_auto_starts_next_conversion() {
        // ADATE=1, ADTS=0 (Free Running): after one ADSC write, conversions
        // continue back-to-back without further ADSC writes.
        let mut adc = enabled_adc(2); // /4
        adc.set_channel_raw(0, 0x100);
        adc.io_write(0x7C, 0x00); // MUX = ADC0
        adc.io_write(0x7B, 0x00); // ADTS = 0 (Free Running)
        // ADEN | ADATE | ADSC | ADPS=2
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADATE) | (1 << ADSC) | 2);

        let completions = tick_and_count(&mut adc, 2 + 100 + 52 * 3);
        assert_eq!(completions, 4, "free-running yields 4 conversions");
        // ADSC stays set (held high) while a conversion is in progress.
        assert!(
            adc.io_read(0x7A).unwrap() & (1 << ADSC) != 0,
            "ADSC stays set during free-running operation"
        );
    }

    #[test]
    fn adate_free_running_periodic_adif() {
        // ADIF should re-assert at every conversion completion in free-running
        // mode; firmware typically clears it (write-1) after each read.
        let mut adc = enabled_adc(2); // /4
        adc.set_channel_raw(0, 100);
        adc.io_write(0x7C, 0x00);
        adc.io_write(0x7B, 0x00);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADATE) | (1 << ADSC) | 2);

        // Drive first conversion to completion.
        run_until_done(&mut adc, 26 * 4);
        assert!(adc.io_read(0x7A).unwrap() & (1 << ADIF) != 0);
        // Firmware clears ADIF (write-1-to-clear), preserves ADATE/ADEN/ADPS.
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADATE) | (1 << ADIF) | 2);
        assert_eq!(adc.io_read(0x7A).unwrap() & (1 << ADIF), 0);

        // Next free-running conversion completes after 13 * 4 = 52 cycles and
        // re-sets ADIF.
        let cycles = run_until_done(&mut adc, 13 * 4 + 10);
        assert_eq!(cycles, 13 * 4, "subsequent free-running = 13 ADC clocks");
        assert!(
            adc.io_read(0x7A).unwrap() & (1 << ADIF) != 0,
            "ADIF re-asserts at each completion"
        );
    }

    #[test]
    fn clearing_adate_stops_free_running() {
        // With ADATE=1 in free-running mode the ADC keeps converting. Once
        // firmware clears ADATE, the in-progress conversion completes and no
        // further conversion starts on its own.
        let mut adc = enabled_adc(2); // /4
        adc.set_channel_raw(0, 50);
        adc.io_write(0x7C, 0x00);
        adc.io_write(0x7B, 0x00);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADATE) | (1 << ADSC) | 2);

        // Complete one conversion.
        run_until_done(&mut adc, 26 * 4);
        // Clear ADATE (and ADIF write-1-to-clear) but keep ADEN.
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADIF) | 2);
        // The auto-started follow-up conversion is in progress; let it finish.
        let _ = tick_and_count(&mut adc, 13 * 4 + 10);
        // After this, no further conversions should start.
        let extra = tick_and_count(&mut adc, 1000);
        assert_eq!(extra, 0, "no auto-start after ADATE cleared");
        assert_eq!(
            adc.io_read(0x7A).unwrap() & (1 << ADSC),
            0,
            "ADSC stays cleared once free-running stops"
        );
    }

    #[test]
    fn adts_nonzero_does_not_auto_trigger() {
        // ADTS != 0 selects other trigger sources (Timer/Comparator/etc.) which
        // are out of scope. With ADATE=1 but ADTS != 0, completion must NOT
        // start a follow-up conversion (no auto-trigger source is modeled).
        let mut adc = enabled_adc(2);
        adc.set_channel_raw(0, 10);
        adc.io_write(0x7C, 0x00);
        adc.io_write(0x7B, 0x01); // ADTS = 1 (Analog Comparator) — unmodeled
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADATE) | (1 << ADSC) | 2);

        run_until_done(&mut adc, 26 * 4);
        // No follow-up: ADSC stays cleared and no more completions occur.
        let extra = tick_and_count(&mut adc, 1000);
        assert_eq!(extra, 0, "ADTS != 0 must not auto-trigger");
        assert_eq!(adc.io_read(0x7A).unwrap() & (1 << ADSC), 0);
    }

    #[test]
    fn adate_clear_with_no_adsc_does_not_start() {
        // ADATE=0 from the start: completion must not auto-trigger anything
        // even if ADTS happens to be 0.
        let mut adc = enabled_adc(2);
        adc.set_channel_raw(0, 10);
        adc.io_write(0x7C, 0x00);
        adc.io_write(0x7B, 0x00);
        adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 2); // no ADATE
        run_until_done(&mut adc, 26 * 4);
        let extra = tick_and_count(&mut adc, 1000);
        assert_eq!(extra, 0, "no auto-trigger without ADATE");
    }

    #[test]
    fn selected_channel_none_for_special_sources() {
        let mut adc = AvrAdc::new();
        adc.admux = 0x0F;
        assert_eq!(adc.selected_channel(), None);
        adc.admux = 0x03;
        assert_eq!(adc.selected_channel(), Some(3));
    }

    // === Property-based tests ===
    use proptest::prelude::*;

    proptest! {
        /// Any injected 10-bit code converts to ADCL/ADCH that reconstruct it
        /// (right-adjusted) regardless of prescaler.
        #[test]
        fn prop_right_adjusted_roundtrip(code in 0u16..=1023, adps in 0u8..8) {
            let mut adc = enabled_adc(adps);
            adc.set_channel_raw(0, code);
            adc.io_write(0x7C, 0x00); // MUX=ADC0, ADLAR=0
            adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | adps);
            run_until_done(&mut adc, 26 * 128);
            let low = adc.io_read(0x78).unwrap() as u16;
            let high = adc.io_read(0x79).unwrap() as u16;
            prop_assert_eq!((high << 8) | low, code);
        }

        /// Left-adjusted result reconstructs the same code via the top 10 bits.
        #[test]
        fn prop_left_adjusted_roundtrip(code in 0u16..=1023) {
            let mut adc = enabled_adc(7);
            adc.set_channel_raw(0, code);
            adc.io_write(0x7C, 1 << ADLAR);
            adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | 7);
            run_until_done(&mut adc, 26 * 128);
            let low = adc.io_read(0x78).unwrap() as u16; // bits[1:0] << 6
            let high = adc.io_read(0x79).unwrap() as u16; // bits[9:2]
            let reconstructed = (high << 2) | (low >> 6);
            prop_assert_eq!(reconstructed, code);
        }

        /// The first conversion starts half an ADC clock after ADEN and takes 25 of them.
        #[test]
        fn prop_first_conversion_timing(adps in 0u8..8) {
            let mut adc = enabled_adc(adps);
            adc.io_write(0x7A, (1 << ADEN) | (1 << ADSC) | adps);
            let cycles = run_until_done(&mut adc, 26 * 128);
            let period = ADC_PRESCALER[adps as usize];
            prop_assert_eq!(cycles, period / 2 + 25 * period);
        }
    }

    /// Runs one conversion with prescaler 2 and returns its result.
    fn convert(adc: &mut AvrAdc, admux: u8) -> u16 {
        adc.io_write(0x7c, admux);
        adc.io_write(0x7a, 0xc0);
        assert!(adc.advance(52));
        adc.observable_result()
    }

    #[test]
    fn a_source_on_aref_is_the_reference() {
        let mut adc = AvrAdc::new();
        adc.set_channel_input_mv(0, 1000);
        adc.set_aref_mv(Some(2000));
        for refs in [0, 0x40, 0xc0] {
            // The switch to AVCC or the amplifier cannot move the pin against the source.
            assert_eq!(convert(&mut adc, refs), 512);
            assert_eq!(convert(&mut adc, refs | 0b1110), 563);
        }
        adc.reset();
        assert_eq!(convert(&mut adc, 0), 512, "a reset does not disconnect it");
        adc.set_aref_mv(None);
        assert_eq!(convert(&mut adc, 0x40), 204);
        assert_eq!(convert(&mut adc, 0xc0), 930);
        // Nothing holds AREF.
        assert_eq!(convert(&mut adc, 0), 1023);
        assert_eq!(convert(&mut adc, 0b1111), 0);
    }

    #[test]
    fn internal_inputs_follow_the_reference() {
        let mut adc = AvrAdc::new();
        for (admux, code) in [
            (0xc8, 292), // 25 °C against 1.1 V
            (0x48, 64),
            (0xce, 1023),
            (0x4e, 225),
        ] {
            assert_eq!(convert(&mut adc, admux), code, "{admux:#x}");
        }
    }

    #[test]
    fn the_input_is_held_before_the_conversion_ends() {
        // Section 24.4: 13.5 ADC clocks into the first conversion, and 1.5 into the next.
        for (first, sample) in [(true, 1 + 27), (false, 1 + 3)] {
            let mut adc = AvrAdc::new();
            adc.set_channel_input_mv(0, 1000);
            if !first {
                convert(&mut adc, 0x40);
            }
            adc.io_write(0x7c, 0x40);
            adc.io_write(0x7a, 0xc0);
            adc.advance(sample - 1);
            adc.set_channel_input_mv(0, 2000);
            adc.advance(1);
            adc.set_channel_input_mv(0, 3000);
            adc.advance(50);
            assert_eq!(adc.observable_result(), 409, "first: {first}");
        }
    }

    #[test]
    fn a_conversion_keeps_its_channel_and_reference() {
        let mut adc = AvrAdc::new();
        adc.set_channel_input_mv(0, 1000);
        adc.set_channel_input_mv(1, 500);
        // Free running with prescaler 2: 25 clocks, then 13.
        adc.io_write(0x7c, 0x40);
        adc.io_write(0x7a, 0xe0);
        adc.advance(26);
        adc.io_write(0x7c, 0xc1);
        adc.advance(25);
        assert_eq!(adc.observable_result(), 204, "the old selection");
        adc.advance(26);
        assert_eq!(adc.observable_result(), 465, "channel 1 against 1.1 V");
    }
}
