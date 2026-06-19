//! RP2040 ADC peripheral (0x4004c000).
//!
//! 12-bit SAR ADC with a 5-input mux (ADC0-3 on GPIO26-29, plus the on-chip
//! temperature sensor on input 4), a 4-entry sample FIFO, and a free-running
//! sample clock derived from `clk_adc` (48 MHz). A single conversion takes
//! 96 ADC clock cycles = 2 us, giving 500 kS/s back-to-back.
//!
//! This is an RP-custom peripheral (DESIGN.md §17): the register model differs
//! between RP2040 and RP2350, so it lives in the RP2040 SoC crate rather than
//! `peripheral-ip`. The structure follows the `timer.rs` flavour — a pure model
//! advanced by virtual time, with `step`/`next_due` driven by `system.rs`.
//!
//! Input voltages are injected by tests / the board layer via
//! [`Adc::set_channel_mv`], keeping the model fully deterministic. The
//! temperature sensor (input 4) reports a fixed model code unless overridden.
//!
//! Registers (offset from base):
//! - CS     (0x00): control & status
//! - RESULT (0x04): last conversion result (12-bit)
//! - FCS    (0x08): FIFO control & status
//! - FIFO   (0x0C): FIFO read port (pop on read)
//! - DIV    (0x10): clock divider INT[23:8].FRAC[7:0] for free-running pacing
//! - INTR   (0x14): raw interrupt status (read-only)
//! - INTE   (0x18): interrupt enable
//! - INTF   (0x1C): interrupt force
//! - INTS   (0x20): interrupt status after masking
//!
//! Known limitations:
//! - DIV.FRAC (fractional clock divider, DIV[7:0]) is stored but NOT honored
//!   for free-running pacing: only the integer part DIV.INT paces conversions
//!   (see [`Adc::sample_interval_ticks`]). On real hardware FRAC dithers the
//!   sample interval so the effective rate is `clk_adc / (INT + FRAC/256 + 1)`;
//!   here the period is computed from INT alone. This is out of scope for the
//!   current phase and is deferred until sub-cycle ADC pacing is needed.

use essiun_core::time::Tick;

/// ADC base address on RP2040.
pub const ADC_BASE: u32 = 0x4004_c000;
/// Size of the ADC register block (4 KB APB slot).
pub const ADC_SIZE: u32 = 0x1000;

/// ADC clock frequency (Hz). `clk_adc` is nominally 48 MHz on RP2040.
const ADC_CLK_HZ: u64 = 48_000_000;
/// System clock used to map virtual ticks to ADC clock cycles.
/// 1 tick = 1 sys_clk cycle (matches `timer.rs`); at 125 MHz, 125 ticks = 1 us.
const SYS_CLK_HZ: u64 = 125_000_000;
/// ADC clock cycles per conversion (datasheet: 96 cycles = 2 us @ 48 MHz).
const CYCLES_PER_CONV: u64 = 96;

/// sys_clk ticks for one conversion (96 / 48 MHz = 2 us = 250 ticks @ 125 MHz).
const TICKS_PER_CONV: u64 = CYCLES_PER_CONV * SYS_CLK_HZ / ADC_CLK_HZ;

// CS register bit positions.
const CS_EN: u32 = 1 << 0;
const CS_TS_EN: u32 = 1 << 1;
const CS_START_ONCE: u32 = 1 << 2;
const CS_START_MANY: u32 = 1 << 3;
const CS_READY: u32 = 1 << 8;
const CS_ERR: u32 = 1 << 9;
const CS_ERR_STICKY: u32 = 1 << 10;
const CS_AINSEL_SHIFT: u32 = 12;
const CS_AINSEL_MASK: u32 = 0x7 << CS_AINSEL_SHIFT; // 3 bits (0-7, 0-4 valid)
const CS_RROBIN_SHIFT: u32 = 16;
const CS_RROBIN_MASK: u32 = 0xFF << CS_RROBIN_SHIFT; // 5 valid inputs but 8-bit field

// FCS register bit positions.
const FCS_EN: u32 = 1 << 0;
const FCS_SHIFT: u32 = 1 << 1;
const FCS_ERR: u32 = 1 << 2;
const FCS_DREQ_EN: u32 = 1 << 3;
const FCS_EMPTY: u32 = 1 << 8;
const FCS_FULL: u32 = 1 << 9;
const FCS_UNDER: u32 = 1 << 10;
const FCS_OVER: u32 = 1 << 11;
const FCS_LEVEL_SHIFT: u32 = 16;
const FCS_LEVEL_MASK: u32 = 0xF << FCS_LEVEL_SHIFT;
const FCS_THRESH_SHIFT: u32 = 24;
const FCS_THRESH_MASK: u32 = 0xF << FCS_THRESH_SHIFT;

// FIFO read-port bit positions.
const FIFO_VAL_MASK: u32 = 0xFFF;
const FIFO_ERR: u32 = 1 << 15;

/// Single interrupt source: FIFO reached its threshold (`INT.FIFO`).
const INT_FIFO: u32 = 1 << 0;

/// FIFO depth (entries).
const FIFO_DEPTH: usize = 4;

/// Number of mux inputs: ADC0-3 + temperature sensor.
pub const NUM_INPUTS: usize = 5;

/// ADC reference voltage in millivolts (3.3 V).
const VREF_MV: u32 = 3300;
/// Maximum 12-bit code.
const MAX_CODE: u32 = 0xFFF;

/// Default temperature-sensor output code.
///
/// RP2040 datasheet §4.9.5: `T = 27 - (V_be - 0.706) / 0.001721`, with
/// `V_be ≈ 0.706 V` at 27 °C. A 12-bit code at 3.3 V Vref:
/// `code = 0.706 / 3.3 * 4096 ≈ 876`.
const TEMP_SENSOR_DEFAULT_CODE: u16 = 876;

/// RP2040 ADC model.
#[derive(Debug, Clone)]
pub struct Adc {
    // --- CS fields ---
    en: bool,
    ts_en: bool,
    start_many: bool,
    ainsel: u8,
    rrobin: u8,
    ready: bool,
    err: bool,
    err_sticky: bool,

    // --- RESULT ---
    result: u16,

    // --- FCS fields ---
    fcs_en: bool,
    fcs_shift: bool,
    fcs_dreq_en: bool,
    fcs_err_en: bool,
    over: bool,
    under: bool,
    thresh: u8,

    // --- FIFO ---
    fifo: [u16; FIFO_DEPTH],
    fifo_head: usize,
    fifo_len: usize,

    // --- DIV (free-running pacing) ---
    div_int: u16,
    div_frac: u8,

    // --- interrupts ---
    inte: u32,
    intf: u32,

    // --- conversion scheduling ---
    /// Tick at which the in-flight conversion completes, if any.
    conv_due: Option<Tick>,
    /// True while a free-running (START_MANY) sequence is active.
    running: bool,

    // --- injected analog inputs (millivolts) ---
    /// Per-channel input voltage in mV. Index 4 is the temperature sensor,
    /// whose raw code is taken from `temp_code` instead.
    input_mv: [u32; NUM_INPUTS],
    /// Temperature-sensor raw 12-bit code (model value).
    temp_code: u16,
}

impl Default for Adc {
    fn default() -> Self {
        Self::new()
    }
}

impl Adc {
    pub fn new() -> Self {
        Self {
            en: false,
            ts_en: false,
            start_many: false,
            ainsel: 0,
            rrobin: 0,
            ready: true,
            err: false,
            err_sticky: false,
            result: 0,
            fcs_en: false,
            fcs_shift: false,
            fcs_dreq_en: false,
            fcs_err_en: false,
            over: false,
            under: false,
            thresh: 0,
            fifo: [0; FIFO_DEPTH],
            fifo_head: 0,
            fifo_len: 0,
            div_int: 0,
            div_frac: 0,
            inte: 0,
            intf: 0,
            conv_due: None,
            running: false,
            input_mv: [0; NUM_INPUTS],
            temp_code: TEMP_SENSOR_DEFAULT_CODE,
        }
    }

    // -----------------------------------------------------------------------
    // Test / board injection API
    // -----------------------------------------------------------------------

    /// Inject an analog input voltage (millivolts) on a given channel (0-3).
    /// Channel 4 is the temperature sensor; use [`Adc::set_temp_code`] for it.
    pub fn set_channel_mv(&mut self, channel: usize, mv: u32) {
        if channel < NUM_INPUTS {
            self.input_mv[channel] = mv;
        }
    }

    /// Override the temperature-sensor raw 12-bit code (input 4).
    pub fn set_temp_code(&mut self, code: u16) {
        self.temp_code = code & MAX_CODE as u16;
    }

    /// Convert a channel's injected voltage to a 12-bit code (saturating).
    fn channel_code(&self, channel: u8) -> u16 {
        if channel as usize == 4 {
            return self.temp_code & MAX_CODE as u16;
        }
        let idx = (channel as usize).min(NUM_INPUTS - 1);
        let mv = self.input_mv[idx].min(VREF_MV);
        ((mv as u64 * MAX_CODE as u64) / VREF_MV as u64) as u16
    }

    // -----------------------------------------------------------------------
    // Conversion / scheduling
    // -----------------------------------------------------------------------

    /// Begin a conversion completing `TICKS_PER_CONV` ticks from `now`.
    fn arm_conversion(&mut self, now: Tick) {
        self.ready = false;
        self.conv_due = Some(Tick(now.0 + TICKS_PER_CONV));
    }

    /// Advance the round-robin AINSEL to the next set bit, if RROBIN is active.
    fn advance_rrobin(&mut self) {
        if self.rrobin == 0 {
            return;
        }
        // Find the next input (wrapping) whose RROBIN bit is set.
        for step in 1..=NUM_INPUTS as u8 {
            let cand = (self.ainsel + step) % (NUM_INPUTS as u8);
            if self.rrobin & (1 << cand) != 0 {
                self.ainsel = cand;
                return;
            }
        }
    }

    /// Complete the in-flight conversion: latch RESULT, push to FIFO (if
    /// enabled), set READY, and schedule the next free-running sample.
    fn complete_conversion(&mut self, now: Tick) {
        let channel = self.ainsel;
        let code = self.channel_code(channel);
        self.result = code;
        self.ready = true;

        if self.fcs_en {
            self.fifo_push(code);
        }

        // Round-robin advances after each conversion.
        self.advance_rrobin();

        // Free-running: schedule the next conversion. DIV pacing is applied
        // via `sample_interval_ticks` (min = one conversion time).
        if self.running && self.en {
            let interval = self.sample_interval_ticks();
            self.conv_due = Some(Tick(now.0 + interval));
            self.ready = false;
        } else {
            self.conv_due = None;
        }
    }

    /// Free-running sample interval in ticks, from DIV.
    ///
    /// Limitation: only the integer divider DIV.INT is honored. DIV.FRAC is
    /// stored by [`Adc::write_div`] but not applied here, so the period is
    /// `(INT + 1)` ADC clock cycles rather than the datasheet's fractional
    /// `(INT + FRAC/256 + 1)`. See the module-level "Known limitations" note.
    fn sample_interval_ticks(&self) -> u64 {
        // DIV.INT == 0 means back-to-back conversions (one conversion time).
        if self.div_int == 0 {
            return TICKS_PER_CONV;
        }
        // Sample period = (INT + 1) ADC clock cycles (FRAC ignored, see above),
        // but never shorter than one conversion (96 cycles). Datasheet: with
        // DIV the ADC starts a new conversion every (INT.FRAC + 1) cycles.
        let period_cycles = (self.div_int as u64 + 1).max(CYCLES_PER_CONV);
        period_cycles * SYS_CLK_HZ / ADC_CLK_HZ
    }

    /// Step the ADC at virtual time `tick`. Returns the FIFO IRQ bitmask to
    /// raise (bit 0 = FIFO threshold reached). Mirrors `timer.step`.
    pub fn step(&mut self, tick: Tick) -> u32 {
        // Complete any conversions whose due time has passed.
        while let Some(due) = self.conv_due {
            if tick.0 < due.0 {
                break;
            }
            self.complete_conversion(due);
            // Guard against pathological zero-interval loops.
            if self.conv_due == Some(due) {
                break;
            }
        }
        self.fifo_irq()
    }

    /// Tick at which the ADC next needs servicing (next conversion completion).
    pub fn next_due(&self) -> Option<Tick> {
        self.conv_due
    }

    /// Whether a conversion is in flight / free-running is active.
    #[inline]
    pub fn is_busy(&self) -> bool {
        self.conv_due.is_some()
    }

    /// Whether any interrupt enable/force bit is set (lets `system.rs` skip
    /// IRQ settling when the ADC can't possibly interrupt).
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.inte != 0 || self.intf != 0
    }

    // -----------------------------------------------------------------------
    // FIFO
    // -----------------------------------------------------------------------

    fn fifo_push(&mut self, code: u16) {
        let mut entry = code & MAX_CODE as u16;
        if self.fcs_shift {
            // SHIFT: right-shift the 12-bit result by 4 to produce 8 bits,
            // suitable for byte DMA.
            entry >>= 4;
        }
        if self.fifo_len >= FIFO_DEPTH {
            // Overflow: drop the sample, set OVER sticky flag.
            self.over = true;
            return;
        }
        let tail = (self.fifo_head + self.fifo_len) % FIFO_DEPTH;
        self.fifo[tail] = entry;
        self.fifo_len += 1;
    }

    fn fifo_pop(&mut self) -> u32 {
        if self.fifo_len == 0 {
            // Underflow: set UNDER sticky flag, return 0.
            self.under = true;
            return 0;
        }
        let val = self.fifo[self.fifo_head] as u32;
        self.fifo_head = (self.fifo_head + 1) % FIFO_DEPTH;
        self.fifo_len -= 1;
        // ERR bit in the FIFO entry reflects the conversion error; the model
        // never injects a conversion error, so it stays clear.
        val & (FIFO_VAL_MASK | FIFO_ERR)
    }

    /// Raw FIFO interrupt: asserted while the FIFO level is greater than the
    /// THRESH watermark (datasheet: `INT.FIFO` = level >= THRESH, THRESH>=1).
    fn fifo_irq_raw(&self) -> u32 {
        if self.thresh != 0 && self.fifo_len as u8 >= self.thresh {
            INT_FIFO
        } else {
            0
        }
    }

    /// Masked FIFO IRQ (after INTE) — used by `system.rs` IRQ settling.
    fn fifo_irq(&self) -> u32 {
        ((self.fifo_irq_raw() | self.intf) & self.inte) & INT_FIFO
    }

    // -----------------------------------------------------------------------
    // Register access
    // -----------------------------------------------------------------------

    /// Non-destructive register read for the debugger (no FIFO pop).
    pub fn debug_read(&self, offset: u32) -> u32 {
        match offset {
            0x00 => self.read_cs(),
            0x04 => self.result as u32,
            0x08 => self.read_fcs(),
            0x0C => {
                // Peek the FIFO head without popping.
                if self.fifo_len == 0 {
                    0
                } else {
                    self.fifo[self.fifo_head] as u32
                }
            }
            0x10 => self.read_div(),
            0x14 => self.fifo_irq_raw(),
            0x18 => self.inte,
            0x1C => self.intf,
            0x20 => (self.fifo_irq_raw() | self.intf) & self.inte,
            _ => 0,
        }
    }

    /// Read an ADC register (`offset` relative to [`ADC_BASE`]).
    /// FIFO reads pop one entry.
    pub fn read(&mut self, offset: u32) -> u32 {
        match offset {
            0x00 => self.read_cs(),
            0x04 => self.result as u32,
            0x08 => self.read_fcs(),
            0x0C => self.fifo_pop(),
            0x10 => self.read_div(),
            0x14 => self.fifo_irq_raw(),
            0x18 => self.inte,
            0x1C => self.intf,
            0x20 => (self.fifo_irq_raw() | self.intf) & self.inte,
            _ => 0,
        }
    }

    fn read_cs(&self) -> u32 {
        let mut v = 0u32;
        if self.en {
            v |= CS_EN;
        }
        if self.ts_en {
            v |= CS_TS_EN;
        }
        if self.start_many {
            v |= CS_START_MANY;
        }
        if self.ready {
            v |= CS_READY;
        }
        if self.err {
            v |= CS_ERR;
        }
        if self.err_sticky {
            v |= CS_ERR_STICKY;
        }
        v |= ((self.ainsel as u32) << CS_AINSEL_SHIFT) & CS_AINSEL_MASK;
        v |= ((self.rrobin as u32) << CS_RROBIN_SHIFT) & CS_RROBIN_MASK;
        v
    }

    fn read_fcs(&self) -> u32 {
        let mut v = 0u32;
        if self.fcs_en {
            v |= FCS_EN;
        }
        if self.fcs_shift {
            v |= FCS_SHIFT;
        }
        if self.fcs_err_en {
            v |= FCS_ERR;
        }
        if self.fcs_dreq_en {
            v |= FCS_DREQ_EN;
        }
        if self.fifo_len == 0 {
            v |= FCS_EMPTY;
        }
        if self.fifo_len >= FIFO_DEPTH {
            v |= FCS_FULL;
        }
        if self.under {
            v |= FCS_UNDER;
        }
        if self.over {
            v |= FCS_OVER;
        }
        v |= ((self.fifo_len as u32) << FCS_LEVEL_SHIFT) & FCS_LEVEL_MASK;
        v |= ((self.thresh as u32) << FCS_THRESH_SHIFT) & FCS_THRESH_MASK;
        v
    }

    fn read_div(&self) -> u32 {
        ((self.div_int as u32) << 8) | (self.div_frac as u32)
    }

    /// Write an ADC register. `now` is the current virtual tick, needed to
    /// schedule conversions started by CS.START_ONCE / START_MANY.
    pub fn write(&mut self, now: Tick, offset: u32, value: u32) {
        match offset {
            0x00 => self.write_cs(now, value),
            0x04 => { /* RESULT is read-only */ }
            0x08 => self.write_fcs(value),
            0x0C => { /* FIFO is read-only */ }
            0x10 => self.write_div(value),
            0x14 => {
                // INTR is the raw status; on RP2040 the FIFO interrupt is
                // derived from the watermark and cannot be cleared by W1C
                // (it clears when the FIFO drains). Writes are ignored.
            }
            0x18 => self.inte = value & INT_FIFO,
            0x1C => self.intf = value & INT_FIFO,
            0x20 => { /* INTS is read-only */ }
            _ => {}
        }
    }

    fn write_cs(&mut self, now: Tick, value: u32) {
        self.en = value & CS_EN != 0;
        self.ts_en = value & CS_TS_EN != 0;
        self.ainsel = ((value & CS_AINSEL_MASK) >> CS_AINSEL_SHIFT) as u8;
        self.rrobin = ((value & CS_RROBIN_MASK) >> CS_RROBIN_SHIFT) as u8;

        // W1C status bits.
        if value & CS_ERR_STICKY != 0 {
            self.err_sticky = false;
        }

        let start_many = value & CS_START_MANY != 0;
        self.start_many = start_many;
        self.running = start_many && self.en;

        // START_ONCE: single conversion (self-clearing).
        let start_once = value & CS_START_ONCE != 0;

        if !self.en {
            // Disabling the ADC aborts any in-flight conversion.
            self.conv_due = None;
            self.running = false;
            self.ready = true;
        } else if (start_once || self.running) && self.conv_due.is_none() {
            // Kick off a conversion if none is in flight.
            self.arm_conversion(now);
        }
    }

    fn write_fcs(&mut self, value: u32) {
        self.fcs_en = value & FCS_EN != 0;
        self.fcs_shift = value & FCS_SHIFT != 0;
        self.fcs_err_en = value & FCS_ERR != 0;
        self.fcs_dreq_en = value & FCS_DREQ_EN != 0;
        // W1C error flags.
        if value & FCS_UNDER != 0 {
            self.under = false;
        }
        if value & FCS_OVER != 0 {
            self.over = false;
        }
        self.thresh = ((value & FCS_THRESH_MASK) >> FCS_THRESH_SHIFT) as u8;
    }

    fn write_div(&mut self, value: u32) {
        // FRAC is stored for register read-back only; it is NOT applied to the
        // free-running sample interval (integer INT pacing only). See the
        // module-level "Known limitations" note and `sample_interval_ticks`.
        self.div_frac = (value & 0xFF) as u8;
        self.div_int = ((value >> 8) & 0xFFFF) as u16;
    }

    /// Whether the ADC FIFO is currently requesting DMA (DREQ).
    /// Asserted when FCS.DREQ_EN is set and the FIFO is non-empty.
    #[inline]
    pub fn dreq_asserted(&self) -> bool {
        self.fcs_dreq_en && self.fifo_len > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: code expected for a given mV at 12-bit / 3.3 V.
    fn code_for_mv(mv: u32) -> u16 {
        ((mv as u64 * MAX_CODE as u64) / VREF_MV as u64) as u16
    }

    /// Enable + START_ONCE on channel `ch`.
    fn start_once(adc: &mut Adc, ch: u8) {
        let cs = CS_EN | CS_START_ONCE | ((ch as u32) << CS_AINSEL_SHIFT);
        adc.write(Tick(0), 0x00, cs);
    }

    #[test]
    fn reset_state() {
        let adc = Adc::new();
        // READY high, FIFO empty, not busy.
        assert_eq!(adc.read_cs() & CS_READY, CS_READY);
        assert_eq!(adc.read_fcs() & FCS_EMPTY, FCS_EMPTY);
        assert!(!adc.is_busy());
        assert!(!adc.has_irq_enabled());
    }

    #[test]
    fn ticks_per_conversion_is_2us() {
        // 96 ADC cycles @ 48 MHz = 2 us; at 125 MHz that is 250 ticks.
        assert_eq!(TICKS_PER_CONV, 250);
    }

    #[test]
    fn injected_voltage_to_result() {
        let mut adc = Adc::new();
        adc.set_channel_mv(0, 1650); // half of Vref → ~0x7FF
        start_once(&mut adc, 0);
        // Conversion not done until TICKS_PER_CONV elapses.
        assert!(!adc.ready);
        adc.step(Tick(TICKS_PER_CONV - 1));
        assert!(!adc.ready, "should not complete early");
        adc.step(Tick(TICKS_PER_CONV));
        assert!(adc.ready);
        assert_eq!(adc.read(0x04), code_for_mv(1650) as u32);
    }

    #[test]
    fn full_scale_and_zero() {
        let mut adc = Adc::new();
        adc.set_channel_mv(1, 3300);
        start_once(&mut adc, 1);
        adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(adc.read(0x04), MAX_CODE);

        adc.set_channel_mv(2, 0);
        start_once(&mut adc, 2);
        adc.step(Tick(2 * TICKS_PER_CONV));
        assert_eq!(adc.read(0x04), 0);
    }

    #[test]
    fn overvoltage_saturates() {
        let mut adc = Adc::new();
        adc.set_channel_mv(0, 5000); // above Vref
        start_once(&mut adc, 0);
        adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(adc.read(0x04), MAX_CODE);
    }

    #[test]
    fn start_once_ready_timing() {
        let mut adc = Adc::new();
        adc.set_channel_mv(0, 825);
        start_once(&mut adc, 0);
        assert_eq!(adc.next_due(), Some(Tick(TICKS_PER_CONV)));
        // READY clears during conversion.
        assert_eq!(adc.read_cs() & CS_READY, 0);
        adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(adc.read_cs() & CS_READY, CS_READY);
        // Single conversion: nothing further scheduled.
        assert_eq!(adc.next_due(), None);
    }

    #[test]
    fn fifo_push_pop_empty_full() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN); // enable FIFO
        adc.set_channel_mv(0, 3300);

        // Run 4 single conversions to fill the FIFO.
        for i in 0..4u64 {
            start_once(&mut adc, 0);
            adc.step(Tick((i + 1) * TICKS_PER_CONV));
        }
        assert_eq!(adc.read_fcs() & FCS_FULL, FCS_FULL);
        assert_eq!(adc.read_fcs() & FCS_EMPTY, 0);
        // LEVEL field shows 4.
        assert_eq!((adc.read_fcs() & FCS_LEVEL_MASK) >> FCS_LEVEL_SHIFT, 4);

        // Pop all 4.
        for _ in 0..4 {
            assert_eq!(adc.read(0x0C), MAX_CODE);
        }
        assert_eq!(adc.read_fcs() & FCS_EMPTY, FCS_EMPTY);
    }

    #[test]
    fn fifo_overflow_sets_over() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN);
        adc.set_channel_mv(0, 1000);
        // 5 conversions into a depth-4 FIFO → overflow.
        for i in 0..5u64 {
            start_once(&mut adc, 0);
            adc.step(Tick((i + 1) * TICKS_PER_CONV));
        }
        assert_eq!(adc.read_fcs() & FCS_OVER, FCS_OVER);
        // W1C clears it.
        adc.write(Tick(0), 0x08, FCS_EN | FCS_OVER);
        assert_eq!(adc.read_fcs() & FCS_OVER, 0);
    }

    #[test]
    fn fifo_underflow_sets_under() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN);
        // Pop from empty FIFO.
        assert_eq!(adc.read(0x0C), 0);
        assert_eq!(adc.read_fcs() & FCS_UNDER, FCS_UNDER);
    }

    #[test]
    fn fcs_shift_produces_8bit() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN | FCS_SHIFT);
        adc.set_channel_mv(0, 3300); // → 0xFFF, shifted >>4 = 0xFF
        start_once(&mut adc, 0);
        adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(adc.read(0x0C), 0xFF);
    }

    #[test]
    fn free_running_periodic_samples() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN);
        adc.set_channel_mv(0, 3300);
        // START_MANY, DIV=0 → back-to-back every TICKS_PER_CONV.
        adc.write(Tick(0), 0x00, CS_EN | CS_START_MANY);

        // After 3 conversion intervals, FIFO should hold 3 samples.
        adc.step(Tick(3 * TICKS_PER_CONV));
        assert_eq!((adc.read_fcs() & FCS_LEVEL_MASK) >> FCS_LEVEL_SHIFT, 3);
    }

    #[test]
    fn div_sets_sample_interval() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN);
        adc.set_channel_mv(0, 3300);
        // DIV.INT = 959 → period = (959+1)=960 cycles (> 96 conv cycles).
        // 960 cycles / 48MHz = 20 us = 2500 ticks.
        adc.write(Tick(0), 0x10, 959 << 8);
        adc.write(Tick(0), 0x00, CS_EN | CS_START_MANY);
        let interval = adc.sample_interval_ticks();
        assert_eq!(interval, 960 * SYS_CLK_HZ / ADC_CLK_HZ);
        assert_eq!(interval, 2500);
        // First conversion completes at TICKS_PER_CONV; next scheduled `interval` later.
        adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(adc.next_due(), Some(Tick(TICKS_PER_CONV + interval)));
    }

    #[test]
    fn start_many_stops_on_disable() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN);
        adc.set_channel_mv(0, 3300);
        adc.write(Tick(0), 0x00, CS_EN | CS_START_MANY);
        assert!(adc.is_busy());
        // Disable.
        adc.write(Tick(0), 0x00, 0);
        assert!(!adc.is_busy());
        assert_eq!(adc.next_due(), None);
    }

    #[test]
    fn fifo_threshold_interrupt() {
        let mut adc = Adc::new();
        // THRESH=2, INTE enabled.
        adc.write(Tick(0), 0x08, FCS_EN | (2 << FCS_THRESH_SHIFT));
        adc.write(Tick(0), 0x18, INT_FIFO);
        adc.set_channel_mv(0, 3300);

        // 1 sample → below threshold, no IRQ.
        start_once(&mut adc, 0);
        let irq = adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(irq, 0);
        assert_eq!(adc.read(0x20), 0); // INTS

        // 2 samples → threshold reached, IRQ fires.
        start_once(&mut adc, 0);
        let irq = adc.step(Tick(2 * TICKS_PER_CONV));
        assert_eq!(irq, INT_FIFO);
        assert_eq!(adc.read(0x20), INT_FIFO);
        assert_eq!(adc.read(0x14), INT_FIFO); // INTR raw

        // Draining below threshold clears the IRQ.
        adc.read(0x0C);
        assert_eq!(adc.read(0x20), 0);
    }

    #[test]
    fn ainsel_channel_selection() {
        let mut adc = Adc::new();
        adc.set_channel_mv(0, 0);
        adc.set_channel_mv(3, 3300);
        start_once(&mut adc, 3);
        adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(adc.read(0x04), MAX_CODE);
        // AINSEL field reads back as 3.
        assert_eq!((adc.read_cs() & CS_AINSEL_MASK) >> CS_AINSEL_SHIFT, 3);
    }

    #[test]
    fn rrobin_cycles_channels() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN);
        adc.set_channel_mv(0, 0);
        adc.set_channel_mv(1, 1100);
        adc.set_channel_mv(2, 2200);
        // RROBIN over channels 0,1,2; start at AINSEL=0.
        let rrobin = 0b0000_0111u32 << CS_RROBIN_SHIFT;
        adc.write(Tick(0), 0x00, CS_EN | CS_START_MANY | rrobin);

        // Three conversions sample channels 0,1,2 in order.
        adc.step(Tick(3 * TICKS_PER_CONV));
        assert_eq!(adc.read(0x0C), code_for_mv(0) as u32);
        assert_eq!(adc.read(0x0C), code_for_mv(1100) as u32);
        assert_eq!(adc.read(0x0C), code_for_mv(2200) as u32);
    }

    #[test]
    fn temperature_sensor_default() {
        let mut adc = Adc::new();
        adc.write(
            Tick(0),
            0x00,
            CS_EN | CS_TS_EN | CS_START_ONCE | (4 << CS_AINSEL_SHIFT),
        );
        adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(adc.read(0x04), TEMP_SENSOR_DEFAULT_CODE as u32);
    }

    #[test]
    fn temperature_sensor_override() {
        let mut adc = Adc::new();
        adc.set_temp_code(1000);
        adc.write(
            Tick(0),
            0x00,
            CS_EN | CS_TS_EN | CS_START_ONCE | (4 << CS_AINSEL_SHIFT),
        );
        adc.step(Tick(TICKS_PER_CONV));
        assert_eq!(adc.read(0x04), 1000);
    }

    #[test]
    fn dreq_asserted_when_enabled_and_nonempty() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x08, FCS_EN | FCS_DREQ_EN);
        assert!(!adc.dreq_asserted()); // empty
        adc.set_channel_mv(0, 3300);
        start_once(&mut adc, 0);
        adc.step(Tick(TICKS_PER_CONV));
        assert!(adc.dreq_asserted());
    }

    #[test]
    fn div_register_roundtrip() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x10, (1234 << 8) | 0x55);
        assert_eq!(adc.read(0x10), (1234 << 8) | 0x55);
    }
}
