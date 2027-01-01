//! RP2040 / RP2350 ADC peripheral.
//!
//! 12-bit SAR ADC with a package-dependent mux: RP2040/RP2350A have four GPIO
//! inputs and temperature on input 4; RP2350B has eight GPIO inputs and
//! temperature on input 8. A 4-entry sample FIFO and a free-running
//! sample clock use nominal 48 MHz `clk_adc` timing. A single conversion takes
//! 96 ADC clock cycles = 2 us, giving 500 kS/s back-to-back.
//!
//! This is an RP-custom peripheral (DESIGN.md §17), so it lives in
//! `rp-common`. The structure follows the `timer.rs` flavour — a pure model
//! advanced by virtual time, with `step`/`next_due` driven by `system.rs`.
//!
//! Input voltages are injected by tests / the board layer via
//! [`Adc::set_channel_mv`], keeping the model fully deterministic. The
//! temperature sensor reports a fixed model code unless overridden.
//!
//! Registers (offset from base):
//! - CS     (0x00): control & status
//! - RESULT (0x04): last conversion result (12-bit)
//! - FCS    (0x08): FIFO control & status
//! - FIFO   (0x0C): FIFO read port (pop on read)
//! - DIV    (0x10): clock divider `INT[23:8].FRAC[7:0]` for free-running pacing
//! - INTR   (0x14): raw interrupt status (read-only)
//! - INTE   (0x18): interrupt enable
//! - INTF   (0x1C): interrupt force
//! - INTS   (0x20): interrupt status after masking
//!
//! Notes:
//! - DIV.FRAC (fractional clock divider, `DIV[7:0]`) is honored via dithering: a
//!   fractional accumulator advances by FRAC each scheduled sample, and once it
//!   reaches 256 an extra ADC clock cycle is inserted. The long-run average
//!   sample period is therefore `(INT + FRAC/256 + 1)` ADC clock cycles, as on
//!   real hardware. The instantaneous period varies by ±1 ADC cycle around
//!   that average.
//! - The minimum sample period is one conversion (CYCLES_PER_CONV = 96 ADC
//!   cycles): if `(INT + FRAC/256 + 1)` is smaller than 96, the model paces at
//!   96 cycles (the converter cannot be over-run).

use mimop::time::Tick;

/// ADC clock frequency (Hz). `clk_adc` is nominally 48 MHz on RP2040.
const ADC_CLK_HZ: u64 = 48_000_000;
/// System clock used to map virtual ticks to ADC clock cycles.
/// 1 tick = 1 sys_clk cycle (matches `timer.rs`); at 125 MHz, 125 ticks = 1 us.
const SYS_CLK_HZ: u64 = 125_000_000;
/// ADC clock cycles per conversion (datasheet: 96 cycles = 2 us @ 48 MHz).
const CYCLES_PER_CONV: u64 = 96;

/// RP2040 sys_clk ticks for one conversion (96 / 48 MHz = 2 us = 250 ticks @ 125 MHz).
#[cfg(test)]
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

/// Bits whose read-back must not be replayed by an atomic alias write.
pub fn w1c_mask(offset: u32) -> u32 {
    match offset {
        0x00 => CS_ERR_STICKY,
        0x08 => FCS_UNDER | FCS_OVER,
        _ => 0,
    }
}

// FIFO read-port bit positions.
const FIFO_VAL_MASK: u32 = 0xFFF;
const FIFO_ERR: u32 = 1 << 15;

/// Single interrupt source: FIFO reached its threshold (`INT.FIFO`).
const INT_FIFO: u32 = 1 << 0;

/// FIFO depth (entries).
const FIFO_DEPTH: usize = 4;

/// RP2040 mux input count: ADC0-3 + temperature sensor.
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

/// Package and clock configuration for the shared ADC model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AdcLayout {
    inputs: u8,
    temp_input: u8,
    ainsel_mask: u32,
    rrobin_mask: u32,
    /// Modelled clk_sys; one emulator tick is one clk_sys cycle.
    sys_clk_hz: u64,
    /// RP2350 AINSEL "is corrected for the package option so only ADC
    /// channels which are bonded are available" (adc.h). The conversion code
    /// of an unbonded selection is unspecified; 0 with ERR clear keeps it
    /// deterministic. RP2040 keeps its historical model, which reads the last
    /// injected input slot for AINSEL 5..=7.
    unbonded_reads_zero: bool,
}

impl AdcLayout {
    pub const RP2040: Self = Self {
        inputs: 5,
        temp_input: 4,
        ainsel_mask: CS_AINSEL_MASK,
        rrobin_mask: CS_RROBIN_MASK,
        sys_clk_hz: SYS_CLK_HZ,
        unbonded_reads_zero: false,
    };
    pub const RP2350A: Self = Self {
        inputs: 5,
        temp_input: 4,
        ainsel_mask: 0xf000,
        rrobin_mask: 0x01ff_0000,
        sys_clk_hz: 150_000_000,
        unbonded_reads_zero: true,
    };
    pub const RP2350B: Self = Self {
        inputs: 9,
        temp_input: 8,
        ainsel_mask: 0xf000,
        rrobin_mask: 0x01ff_0000,
        sys_clk_hz: 150_000_000,
        unbonded_reads_zero: true,
    };
}

/// RP ADC model; [`AdcLayout`] selects the RP2040 or RP2350 package.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Adc {
    layout: AdcLayout,
    // --- CS fields ---
    en: bool,
    ts_en: bool,
    start_many: bool,
    ainsel: u8,
    rrobin: u16,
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
    /// Fractional-cycle accumulator for DIV.FRAC dithering. Carries 0..255
    /// 1/256-cycle units; when it reaches 256, one extra ADC clock cycle is
    /// added to the next sample interval and 256 is subtracted, so the long-run
    /// average period is `(INT + FRAC/256 + 1)` cycles.
    div_frac_acc: u16,
    /// Sub-tick phase accumulator for converting ADC cycles to sys-clock ticks
    /// without drift. Holds the remainder of `period_cycles * sys_clk_hz`
    /// modulo ADC_CLK_HZ across calls, so the cumulative interval matches
    /// the exact rational mapping `cycles * sys_clk_hz / ADC_CLK_HZ`.
    tick_phase_acc: u32,

    // --- interrupts ---
    inte: u32,
    intf: u32,

    // --- conversion scheduling ---
    /// Tick at which the in-flight conversion completes, if any.
    conv_due: Option<Tick>,
    /// True while a free-running (START_MANY) sequence is active.
    running: bool,

    // --- injected analog inputs (millivolts) ---
    /// Per-channel input voltage in mV; the package temperature input uses
    /// `temp_code` instead.
    input_mv: [u32; 9],
    /// Temperature-sensor raw 12-bit code (model value).
    temp_code: u16,
}

impl Default for Adc {
    fn default() -> Self {
        Self::new()
    }
}

impl Adc {
    pub fn defer(&mut self, ticks: u64) {
        if let Some(t) = &mut self.conv_due {
            t.0 = t.0.saturating_add(ticks);
        }
    }
    /// Package and clock geometry selected at construction.
    pub fn layout(&self) -> AdcLayout {
        self.layout
    }

    /// Guard indices used by the conversion FIFO after untrusted restore.
    pub fn valid_saved_state(&self) -> bool {
        self.fifo_head < FIFO_DEPTH
            && self.fifo_len <= FIFO_DEPTH
            && (1..=self.input_mv.len() as u8).contains(&self.layout.inputs)
            && self.layout.temp_input < self.input_mv.len() as u8
            && self.layout.sys_clk_hz != 0
    }

    /// Host analog inputs survive a peripheral reset.
    pub fn reset_keep_host_inputs(&mut self) {
        let input_mv = self.input_mv;
        let temp_code = self.temp_code;
        *self = Self::with_layout(self.layout);
        self.input_mv = input_mv;
        self.temp_code = temp_code;
    }
    pub fn new() -> Self {
        Self::with_layout(AdcLayout::RP2040)
    }

    pub fn with_layout(layout: AdcLayout) -> Self {
        Self {
            layout,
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
            div_frac_acc: 0,
            tick_phase_acc: 0,
            inte: 0,
            intf: 0,
            conv_due: None,
            running: false,
            input_mv: [0; 9],
            temp_code: TEMP_SENSOR_DEFAULT_CODE,
        }
    }

    fn ticks_per_conv(&self) -> u64 {
        CYCLES_PER_CONV * self.layout.sys_clk_hz / ADC_CLK_HZ
    }

    // -----------------------------------------------------------------------
    // Test / board injection API
    // -----------------------------------------------------------------------

    /// Inject a GPIO analog input voltage in millivolts.
    /// Use [`Adc::set_temp_code`] for the package temperature input.
    pub fn set_channel_mv(&mut self, channel: usize, mv: u32) {
        let slots = if self.layout.unbonded_reads_zero {
            self.layout.temp_input as usize
        } else {
            self.layout.inputs as usize
        };
        if channel < slots {
            self.input_mv[channel] = mv;
        }
    }

    /// Override the temperature-sensor raw 12-bit code.
    pub fn set_temp_code(&mut self, code: u16) {
        self.temp_code = code & MAX_CODE as u16;
    }

    /// Convert a channel's injected voltage to a 12-bit code (saturating).
    fn channel_code(&self, channel: u8) -> u16 {
        if channel == self.layout.temp_input {
            return self.temp_code & MAX_CODE as u16;
        }
        // The datasheet does not specify a conversion code for unbonded inputs.
        // Zero with ERR clear keeps their read-back deterministic.
        if channel >= self.layout.inputs && self.layout.unbonded_reads_zero {
            return 0;
        }
        let idx = (channel as usize).min(self.layout.inputs as usize - 1);
        let mv = self.input_mv[idx].min(VREF_MV);
        ((mv as u64 * MAX_CODE as u64) / VREF_MV as u64) as u16
    }

    // -----------------------------------------------------------------------
    // Conversion / scheduling
    // -----------------------------------------------------------------------

    /// Begin a conversion using the layout's ADC timing from `now`.
    fn arm_conversion(&mut self, now: Tick) {
        self.ready = false;
        self.conv_due = Some(Tick(now.0 + self.ticks_per_conv()));
    }

    /// Advance the round-robin AINSEL to the next set bit, if RROBIN is active.
    fn advance_rrobin(&mut self) {
        if self.rrobin == 0 {
            return;
        }
        let inputs = self.layout.inputs;
        // An unbonded RP2350 selection restarts the scan at input 0.
        let from = if self.ainsel >= inputs && self.layout.unbonded_reads_zero {
            inputs - 1
        } else {
            self.ainsel
        };
        for step in 1..=inputs {
            let cand = (from + step) % inputs;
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
        // via `next_sample_interval_ticks` (min = one conversion time, FRAC
        // dithering applied here).
        if self.running && self.en {
            let interval = self.next_sample_interval_ticks();
            self.conv_due = Some(Tick(now.0 + interval));
            self.ready = false;
        } else {
            self.conv_due = None;
        }
    }

    /// Free-running sample interval (in ticks) for the *next* sample, advancing
    /// both the FRAC accumulator and a sys-clock phase accumulator so the
    /// long-run average exactly matches `(INT + FRAC/256 + 1)` ADC clock
    /// cycles. Instantaneous period is either `(INT + 1)` or `(INT + 2)`
    /// cycles (cycle-quantum dither), with an additional ±1 tick of
    /// sys-clock rounding spread across calls. Floors at one conversion
    /// (96 ADC cycles) to keep the converter from being over-run.
    fn next_sample_interval_ticks(&mut self) -> u64 {
        // INT=0 && FRAC=0: back-to-back conversions (one conversion time).
        if self.div_int == 0 && self.div_frac == 0 {
            return self.ticks_per_conv();
        }
        // FRAC dither: each call adds FRAC/256 cycle on average.
        let extra = if self.div_frac != 0 {
            self.div_frac_acc += self.div_frac as u16;
            if self.div_frac_acc >= 256 {
                self.div_frac_acc -= 256;
                1
            } else {
                0
            }
        } else {
            0
        };
        // Sample period = (INT + 1) + FRAC dither, floored at one conversion.
        let base_cycles = self.div_int as u64 + 1 + extra;
        let period_cycles = base_cycles.max(CYCLES_PER_CONV);
        // Cycles -> ticks with sub-tick precision retained across calls so
        // long-run drift is zero. ticks = period_cycles * self.layout.sys_clk_hz /
        // ADC_CLK_HZ, with the remainder folded into `tick_phase_acc`.
        let numer = period_cycles * self.layout.sys_clk_hz + self.tick_phase_acc as u64;
        self.tick_phase_acc = (numer % ADC_CLK_HZ) as u32;
        numer / ADC_CLK_HZ
    }

    /// Non-mutating peek of the next sample interval (no FRAC accumulator
    /// advance). Used by tests and any read-only inspection. Reports the
    /// *current* base interval assuming no dither carry — actual periods may
    /// differ by ±1 ADC cycle. Floors at one conversion.
    #[cfg(test)]
    fn sample_interval_ticks_peek(&self) -> u64 {
        if self.div_int == 0 && self.div_frac == 0 {
            return self.ticks_per_conv();
        }
        let base_cycles = self.div_int as u64 + 1;
        let period_cycles = base_cycles.max(CYCLES_PER_CONV);
        period_cycles * self.layout.sys_clk_hz / ADC_CLK_HZ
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

    /// Read an ADC register (`offset` relative to the ADC base).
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
        v |= ((self.ainsel as u32) << CS_AINSEL_SHIFT) & self.layout.ainsel_mask;
        v |= ((self.rrobin as u32) << CS_RROBIN_SHIFT) & self.layout.rrobin_mask;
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
        self.ainsel = ((value & self.layout.ainsel_mask) >> CS_AINSEL_SHIFT) as u8;
        self.rrobin = ((value & self.layout.rrobin_mask) >> CS_RROBIN_SHIFT) as u16;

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
        // Both INT and FRAC are honored; FRAC dithers the per-sample interval
        // by ±1 ADC clock cycle so the long-run average matches the datasheet
        // formula `(INT + FRAC/256 + 1)` cycles. See the module-level note and
        // `next_sample_interval_ticks`. Writing DIV resets the FRAC accumulator
        // so a fresh `INT.FRAC` setting starts from a clean phase.
        self.div_frac = (value & 0xFF) as u8;
        self.div_int = ((value >> 8) & 0xFFFF) as u16;
        self.div_frac_acc = 0;
        self.tick_phase_acc = 0;
    }

    /// Whether the ADC FIFO is currently requesting DMA (DREQ).
    /// FCS.THRESH counts from 1. The datasheet gives no meaning to 0, which acts as 1 here.
    #[inline]
    pub fn dreq_asserted(&self) -> bool {
        self.fcs_dreq_en && self.fifo_len as u8 >= self.thresh.max(1)
    }
}

impl mimop::state::RestoreState for Adc {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState("Adc state".into()))
        }
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rp2350_package_inputs_and_unbonded_conversion() {
        let mut a = Adc::with_layout(AdcLayout::RP2350A);
        a.set_temp_code(1234);
        start_once(&mut a, 4);
        a.step(Tick(300));
        assert_eq!(a.read(0x04), 1234);
        start_once(&mut a, 15);
        a.step(Tick(600));
        assert_eq!(a.read(0x04), 0);
        assert_eq!(a.read(0x00) & CS_ERR, 0);
        assert_eq!(a.read(0x00) & 0xf000, 0xf000);

        let mut b = Adc::with_layout(AdcLayout::RP2350B);
        b.set_channel_mv(7, 3300);
        b.set_temp_code(2345);
        start_once(&mut b, 7);
        b.step(Tick(300));
        assert_eq!(b.read(0x04), 4095);
        start_once(&mut b, 8);
        b.step(Tick(600));
        assert_eq!(b.read(0x04), 2345);
    }

    #[test]
    fn rp2350_cs_fields_and_round_robin() {
        let mut adc = Adc::with_layout(AdcLayout::RP2350B);
        adc.write(
            Tick(0),
            0,
            CS_EN | CS_START_ONCE | (15 << 12) | (0x1ff << 16),
        );
        assert_eq!(adc.read(0) & 0x01ff_f000, 0x01ff_f000);
        adc.step(Tick(300));
        assert_eq!((adc.read(0) >> 12) & 15, 0);
        adc.write(
            Tick(300),
            0,
            CS_EN | CS_START_ONCE | (7 << 12) | (1 << 8 << 16),
        );
        adc.step(Tick(600));
        assert_eq!((adc.read(0) >> 12) & 15, 8);

        let mut a = Adc::with_layout(AdcLayout::RP2350A);
        a.write(
            Tick(0),
            0,
            CS_EN | CS_START_ONCE | (4 << 12) | (1 << 8 << 16),
        );
        a.step(Tick(300));
        assert_eq!((a.read(0) >> 12) & 15, 4);
    }

    #[test]
    fn rp2350_conversion_and_div_timing() {
        let mut adc = Adc::with_layout(AdcLayout::RP2350A);
        start_once(&mut adc, 0);
        assert_eq!(adc.next_due(), Some(Tick(300)));
        adc.step(Tick(299));
        assert!(adc.is_busy());
        adc.step(Tick(300));
        assert!(!adc.is_busy());
        adc.write(Tick(300), 0, CS_EN | CS_START_MANY);
        adc.step(Tick(900));
        assert_eq!(adc.next_due(), Some(Tick(1200)));
        adc.write(Tick(900), 0x10, 959 << 8);
        adc.step(Tick(1200));
        assert_eq!(adc.next_due(), Some(Tick(4200)));
    }

    #[test]
    fn rp2350_reset_keeps_layout_and_inputs() {
        let mut adc = Adc::with_layout(AdcLayout::RP2350B);
        adc.set_channel_mv(7, 3300);
        adc.set_temp_code(1234);
        adc.reset_keep_host_inputs();
        start_once(&mut adc, 7);
        adc.step(Tick(300));
        assert_eq!(adc.read(4), 4095);
        start_once(&mut adc, 8);
        adc.step(Tick(600));
        assert_eq!(adc.read(4), 1234);
    }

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
        let interval = adc.sample_interval_ticks_peek();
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
        adc.write(Tick(TICKS_PER_CONV), 0x08, FCS_EN | FCS_DREQ_EN | 2 << 24);
        assert!(!adc.dreq_asserted());
        adc.write(Tick(TICKS_PER_CONV), 0x08, FCS_EN | FCS_DREQ_EN | 1 << 24);
        assert!(adc.dreq_asserted());
    }

    #[test]
    fn div_register_roundtrip() {
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x10, (1234 << 8) | 0x55);
        assert_eq!(adc.read(0x10), (1234 << 8) | 0x55);
    }

    #[test]
    fn div_frac_zero_equivalent_to_old_behavior() {
        // Regression guard: with FRAC=0, the per-sample interval matches the
        // previous integer-only behavior for any INT (no FRAC dither, no
        // sub-tick phase accumulation since 960*SYS_CLK_HZ % ADC_CLK_HZ = 0).
        let mut adc = Adc::new();
        // INT=0, FRAC=0 -> back-to-back (TICKS_PER_CONV).
        adc.write(Tick(0), 0x10, 0);
        assert_eq!(adc.next_sample_interval_ticks(), TICKS_PER_CONV);
        // INT=959, FRAC=0 -> 960 cycles. SYS/ADC = 125/48; 960 = 48*20, so
        // 960 * SYS / ADC = 2500 ticks exactly, with zero remainder.
        adc.write(Tick(0), 0x10, 959 << 8);
        let expected_ticks = 960 * SYS_CLK_HZ / ADC_CLK_HZ;
        assert_eq!(expected_ticks, 2500);
        for _ in 0..4 {
            assert_eq!(adc.next_sample_interval_ticks(), expected_ticks);
        }
    }

    #[test]
    fn div_frac_dithers_to_correct_average() {
        // INT=200, FRAC=128 -> per-sample period averages
        // (200 + 128/256 + 1) = 201.5 ADC clock cycles.
        // Two consecutive samples sum to 403 ADC cycles exactly:
        // acc 0+128=128 -> no carry -> 201 cycles
        // acc 128+128=256 -> carry -> 202 cycles
        // The model converts that cumulatively to ticks with a sub-tick phase
        // accumulator, so the two-sample sum equals exactly
        // `403 * SYS_CLK_HZ / ADC_CLK_HZ` ticks (computed as one fraction).
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x10, (200u32 << 8) | 128);
        let t1 = adc.next_sample_interval_ticks();
        let t2 = adc.next_sample_interval_ticks();
        // The two-sample sum matches the exact rational mapping for 403 cycles.
        assert_eq!(t1 + t2, 403 * SYS_CLK_HZ / ADC_CLK_HZ);
        // The average sits strictly between FRAC=0/INT=200 (201 cycles) and
        // FRAC=0/INT=201 (202 cycles) periods, demonstrating the fraction is
        // honored. Use `2*` comparison to avoid integer-division loss.
        let two_avg = t1 + t2;
        assert!(two_avg > 2 * (201 * SYS_CLK_HZ / ADC_CLK_HZ));
        assert!(two_avg < 2 * (202 * SYS_CLK_HZ / ADC_CLK_HZ));
    }

    #[test]
    fn div_frac_long_run_average_matches_formula() {
        // Over many samples, the running sum should equal
        // `cycles_total * SYS_CLK_HZ / ADC_CLK_HZ` ticks exactly (no drift),
        // where cycles_total = N*(INT+1) + (N*FRAC)/256.
        let mut adc = Adc::new();
        // FRAC=192 (3/4): with N multiple of 256, exactly (N*3/4) carries.
        adc.write(Tick(0), 0x10, (200u32 << 8) | 192);
        let n: u64 = 256;
        let mut total_ticks = 0u64;
        for _ in 0..n {
            total_ticks += adc.next_sample_interval_ticks();
        }
        let expected_cycles = n * 201 + (n * 192) / 256;
        assert_eq!(total_ticks, expected_cycles * SYS_CLK_HZ / ADC_CLK_HZ);
    }

    #[test]
    fn div_frac_clamped_at_one_conversion() {
        // INT=0, FRAC=128: nominal period 1.5 ADC cycles, but the converter
        // cannot run faster than 96 cycles per sample. The model floors at
        // CYCLES_PER_CONV ticks.
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x10, 128);
        assert_eq!(adc.next_sample_interval_ticks(), TICKS_PER_CONV);
        // After several samples we should still be at the floor.
        for _ in 0..8 {
            assert_eq!(adc.next_sample_interval_ticks(), TICKS_PER_CONV);
        }
    }

    #[test]
    fn div_frac_write_resets_accumulator() {
        // Sanity: writing DIV clears the FRAC accumulator so a fresh INT.FRAC
        // setting starts in a clean phase (e.g. first sample never carries).
        let mut adc = Adc::new();
        adc.write(Tick(0), 0x10, (200u32 << 8) | 128);
        // First sample should be 201 cycles (no carry yet).
        assert_eq!(
            adc.next_sample_interval_ticks(),
            201 * SYS_CLK_HZ / ADC_CLK_HZ
        );
        // Re-write DIV -> accumulator resets.
        adc.write(Tick(0), 0x10, (200u32 << 8) | 128);
        // The new first sample should again be 201 cycles, not 202.
        assert_eq!(
            adc.next_sample_interval_ticks(),
            201 * SYS_CLK_HZ / ADC_CLK_HZ
        );
    }

    proptest::proptest! {
        /// Property: with the sub-tick phase accumulator, the cumulative
        /// per-sample tick sum equals the exact rational mapping of total
        /// ADC cycles to sys-clock ticks. Pins the FRAC dithering to the
        /// datasheet formula `(INT + FRAC/256 + 1)` with no long-run drift.
        /// INT >= 200 keeps the per-sample period above the conversion floor.
        #[test]
        fn div_frac_no_drift(
            int_val in 200u16..=4000u16,
            frac in 0u8..=255u8,
            n in 1u64..=512u64,
        ) {
            let mut adc = Adc::new();
            adc.write(Tick(0), 0x10, ((int_val as u32) << 8) | (frac as u32));
            let mut total = 0u64;
            for _ in 0..n {
                total += adc.next_sample_interval_ticks();
            }
            // Total ADC cycles = N*(INT+1) + carries, with carries equal to
            // floor((N*FRAC + start_acc) / 256) starting from acc=0.
            let expected_cycles = n * (int_val as u64 + 1) + (n * frac as u64) / 256;
            // Per-call rounding remainder accumulates in `tick_phase_acc`, so
            // the cumulative tick sum matches the exact rational mapping
            // (cycles * SYS_CLK_HZ) / ADC_CLK_HZ (integer division of the
            // total, not the per-step total).
            let expected_ticks = expected_cycles * SYS_CLK_HZ / ADC_CLK_HZ;
            proptest::prop_assert_eq!(total, expected_ticks);
        }
    }
}
