use mimop::time::Tick;

/// RP2040 / RP2350 PWM peripheral.
///
/// 8 (RP2040) or 12 (RP2350) PWM slices, each driving two outputs (A/B) that map to a pair
/// of GPIO pins when IO_BANK0 FUNCSEL selects the PWM function (func 4).
///
/// Design (DESIGN.md §6.2): "PWM は edge 数が性能の主因になりやすいため、観測系と
/// 出力生成を分離する". This module separates two concerns:
///
/// - **State machine (counter advancement)**: [`Pwm::step`] / [`Pwm::next_due`]
///   advance each enabled slice's free-running counter on the divided clock and
///   raise wrap interrupts. This is the only part that touches virtual time.
/// - **Output generation / observation**: output levels are NOT materialized as
///   edge events. Instead they are computed on demand from `(CTR vs CC)` by
///   [`Pwm::output_a`] / [`Pwm::output_b`] / [`Pwm::gpio_outputs`]. Observers
///   (GPIO resolution, waveform display) query the level when they need it, so
///   the counter loop never pays per-edge cost.
///
/// Registers (per slice x, base + 0x14*x):
/// - CHx_CSR (+0x00): EN(0), PH_CORRECT(1), A_INV(2), B_INV(3), DIVMODE(5:4),
///   PH_RET(6), PH_ADV(7)
/// - CHx_DIV (+0x04): FRAC(3:0), INT(11:4) — 8.4 fixed-point clock divider
/// - CHx_CTR (+0x08): 16-bit counter (read/write)
/// - CHx_CC  (+0x0C): A(15:0), B(31:16) — compare values (duty)
/// - CHx_TOP (+0x10): 16-bit wrap value (reset 0xFFFF)
///
/// Global registers (RP2040 offsets; RP2350 in [`PwmLayout`]):
/// - EN   (0xA0): per-slice enable bits (mirrors each CSR.EN bit)
/// - INTR (0xA4): raw interrupt status (write-1-to-clear)
/// - INTE (0xA8): interrupt enable
/// - INTF (0xAC): interrupt force
/// - INTS (0xB0): masked interrupt status (read-only) = (INTR | INTF) & INTE
///
/// # B-pin driven DIVMODE
///
/// The non-free-running modes (`BHigh` gated, `BRising`, `BFalling`) are
/// driven by the level/edge of the B-channel input pin. The SoC integration
/// layer (system.rs) is responsible for observing the current B-pin level
/// (the input of the GPIO mapped to this slice's B channel) and forwarding
/// it via [`Pwm::observe_b_pin`] before calling [`Pwm::step`] each tick.
///
/// - `BHigh`: counter advances on the divided clock while the B pin is high.
/// - `BRising`: counter advances by one on each 0->1 transition.
/// - `BFalling`: counter advances by one on each 1->0 transition.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Pwm {
    layout: PwmLayout,
    slices: [Slice; 12],
    /// Enabled slices, mirrored from CSR.EN.
    // Cache: derived from the per-slice CSR registers.
    #[serde(skip)]
    enabled_mask: u16,
    /// Enabled slices whose divided clock advances during `step`.
    // Cache: derived from CSR.EN and DIVMODE.
    #[serde(skip)]
    stepping_mask: u16,
    /// Enabled slices that sample a B pin.
    #[serde(skip)]
    b_pin_mask: u16,
    /// Raw wrap interrupt status, one bit per slice (write-1-to-clear).
    intr: u16,
    #[serde(skip)]
    wraps: u16,
    /// Interrupt enable, one bit per slice.
    inte: [u16; 2],
    /// Interrupt force, one bit per slice.
    intf: [u16; 2],
    /// First source tick not yet reflected in the registers during a batch.
    #[serde(skip)]
    lazy_anchor: Option<u64>,
}

/// Number of PWM slices on RP2040.
pub const NUM_SLICES: usize = 8;

/// Register map variant. RP2350 has 12 slices, moves EN/INTR to 0xF0/0xF4
/// and splits the interrupt into two banks (IRQ0_* / IRQ1_*) that share INTR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PwmLayout {
    RP2040,
    RP2350,
}

impl PwmLayout {
    fn num_slices(self) -> usize {
        match self {
            Self::RP2040 => 8,
            Self::RP2350 => 12,
        }
    }
    fn global_base(self) -> u32 {
        match self {
            Self::RP2040 => 0xa0,
            Self::RP2350 => 0xf0,
        }
    }
    fn slice_mask(self) -> u16 {
        (1u16 << self.num_slices()) - 1
    }
}

const CSR_EN: u32 = 1 << 0;
const CSR_PH_CORRECT: u32 = 1 << 1;
const CSR_A_INV: u32 = 1 << 2;
const CSR_B_INV: u32 = 1 << 3;
const CSR_DIVMODE_SHIFT: u32 = 4;
const CSR_DIVMODE_MASK: u32 = 0b11 << CSR_DIVMODE_SHIFT;
const CSR_PH_RET: u32 = 1 << 6;
const CSR_PH_ADV: u32 = 1 << 7;
const CSR_WRITE_MASK: u32 =
    CSR_EN | CSR_PH_CORRECT | CSR_A_INV | CSR_B_INV | CSR_DIVMODE_MASK | CSR_PH_RET | CSR_PH_ADV;

/// DIVMODE field values (CSR bits 5:4).
///
/// All four modes are functionally wired. Non-free-running modes consume the
/// B-pin level/edge supplied via [`Pwm::observe_b_pin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum DivMode {
    /// Free-running: counter advances on the divided system clock.
    FreeRunning,
    /// Gated by the B pin level (high level enables counting; uses the
    /// divided system clock while gated open).
    BHigh,
    /// Rising edge on B pin advances the counter by one.
    BRising,
    /// Falling edge on B pin advances the counter by one.
    BFalling,
}

impl DivMode {
    fn from_csr(csr: u32) -> Self {
        match (csr & CSR_DIVMODE_MASK) >> CSR_DIVMODE_SHIFT {
            0 => DivMode::FreeRunning,
            1 => DivMode::BHigh,
            2 => DivMode::BRising,
            _ => DivMode::BFalling,
        }
    }
}

/// Per-slice PWM state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Slice {
    csr: u32,
    /// 8.4 fixed-point divider: INT in [11:4], FRAC in [3:0]. Reset value 1.0.
    div: u32,
    /// 16-bit counter.
    ctr: u16,
    /// Compare register: A in [15:0], B in [31:16].
    cc: u32,
    /// 16-bit wrap value (reset 0xFFFF).
    top: u16,
    pending_top: Option<u16>,
    /// Fractional divider accumulator, in units of 1/16 source clock.
    /// Counter advances by one whenever this reaches `div` (8.4 fixed point).
    frac_accum: u32,
    /// Phase-correct direction: false = counting up, true = counting down.
    counting_down: bool,
    /// Last observed B-pin level (for edge detection / gating). The SoC
    /// integration layer feeds this via [`Pwm::observe_b_pin`].
    b_pin_high: bool,
}

impl Slice {
    fn new() -> Self {
        Self {
            csr: 0,
            div: 0x10, // 1.0 in 8.4 fixed point (INT=1, FRAC=0)
            ctr: 0,
            cc: 0,
            top: 0xFFFF,
            pending_top: None,
            frac_accum: 0,
            counting_down: false,
            b_pin_high: false,
        }
    }

    #[inline]
    fn enabled(&self) -> bool {
        self.csr & CSR_EN != 0
    }

    #[inline]
    fn ph_correct(&self) -> bool {
        self.csr & CSR_PH_CORRECT != 0
    }

    #[inline]
    fn div_mode(&self) -> DivMode {
        DivMode::from_csr(self.csr)
    }

    #[inline]
    fn cc_a(&self) -> u16 {
        self.cc as u16
    }

    #[inline]
    fn cc_b(&self) -> u16 {
        (self.cc >> 16) as u16
    }

    /// Effective divider as an 8.4 fixed-point value. A DIV of 0 behaves as
    /// the maximum divider (matches RP2040: INT=0 means divide by 256).
    #[inline]
    fn div_fixed(&self) -> u32 {
        let d = self.div & 0xFFF;
        if d == 0 { 0x1000 } else { d }
    }

    /// Compute the raw output level for channel A from the current counter,
    /// before applying A_INV. High while CTR < CC.A.
    ///
    /// Output generation is intentionally derived from state, not produced as
    /// edge events (see module docs).
    #[inline]
    fn raw_output_a(&self) -> bool {
        self.ctr < self.cc_a()
    }

    #[inline]
    fn raw_output_b(&self) -> bool {
        self.ctr < self.cc_b()
    }

    /// Resolved A output level including the A_INV inversion bit.
    #[inline]
    fn output_a(&self) -> bool {
        self.raw_output_a() ^ (self.csr & CSR_A_INV != 0)
    }

    #[inline]
    fn output_b(&self) -> bool {
        self.raw_output_b() ^ (self.csr & CSR_B_INV != 0)
    }

    /// Advance the counter by one PWM clock edge. Returns true if the slice
    /// wrapped (reached TOP), which raises the wrap interrupt.
    ///
    /// In trailing-edge mode (PH_CORRECT=0) the counter counts 0..=TOP and
    /// wraps to 0. In phase-correct mode (PH_CORRECT=1) it counts up to TOP
    /// then back down to 0; the wrap interrupt fires once per period when the
    /// counter returns to 0 (matches RP2040: IRQ at the bottom in PH_CORRECT).
    fn advance_counter(&mut self) -> bool {
        let wrapped = self.counter_edge();
        if wrapped {
            self.latch_top();
        }
        wrapped
    }
    fn latch_top(&mut self) {
        if let Some(top) = self.pending_top.take() {
            self.top = top;
        }
    }
    fn counter_edge(&mut self) -> bool {
        if self.ph_correct() {
            // Degenerate TOP=0: counter stays at 0 and wraps every edge.
            if self.top == 0 {
                self.ctr = 0;
                self.counting_down = false;
                return true;
            }
            if self.counting_down {
                if self.ctr == 0 {
                    self.counting_down = false;
                    return true;
                }
                self.ctr -= 1;
                if self.ctr == 0 {
                    // Reached bottom: turn around for the next edge. The wrap
                    // interrupt fires here, once per 2*TOP-edge period.
                    self.counting_down = false;
                    return true;
                }
                false
            } else if self.ctr >= self.top {
                // At (or above) TOP we must turn around instead of incrementing.
                // A guest can write any 16-bit value to CTR (which resets the
                // direction to "up"), so `ctr` may already be == TOP or even
                // > TOP. Incrementing here would overflow `u16` (debug panic /
                // release wrap to 0). Real hardware turns around at TOP, so we
                // count down one step and flip direction. For ctr > TOP this
                // safely converges back into the [0, TOP] range.
                self.counting_down = true;
                self.ctr -= 1;
                if self.ctr == 0 {
                    self.counting_down = false;
                    true
                } else {
                    false
                }
            } else {
                self.ctr += 1;
                if self.ctr >= self.top {
                    // Reached top: turn around for the next edge.
                    self.counting_down = true;
                }
                false
            }
        } else if self.ctr >= self.top {
            self.ctr = 0;
            true
        } else {
            self.ctr += 1;
            false
        }
    }

    /// Drive the fractional divider for one source-clock tick (free-running
    /// mode). Returns whether an edge wrapped the counter. For DIV below 1.0,
    /// which the SDK never programs, the emulator emits one edge per tick and
    /// holds the accumulator fixed to avoid unbounded overflow. This is an
    /// emulator choice; the datasheet does not define hardware behavior here.
    fn tick_divided(&mut self) -> bool {
        let div = self.div_fixed();
        if div < 16 {
            return self.advance_counter();
        }
        // Accumulate one source clock (16 sixteenths). When the accumulator
        // reaches the divider value, emit one counter edge and subtract.
        self.frac_accum += 16;
        if self.frac_accum >= div {
            self.frac_accum -= div;
            self.advance_counter()
        } else {
            false
        }
    }

    /// Count divided edges without iterating over source ticks. DIV writes may
    /// leave the accumulator above the new divider until its backlog drains.
    fn divided_edges(&mut self, ticks: u64) -> u64 {
        let d = self.div_fixed() as u64;
        if d < 16 || ticks == 0 {
            return ticks;
        }
        let a = self.frac_accum as u64;
        if d == 16 {
            return ticks;
        }
        let backlog = if a >= d { (a - d) / (d - 16) + 1 } else { 0 };
        let used = ticks.min(backlog);
        let remainder = a - used * (d - 16);
        if used == ticks {
            self.frac_accum = remainder as u32;
            return used;
        }
        let total = remainder as u128 + 16u128 * (ticks - used) as u128;
        self.frac_accum = (total % d as u128) as u32;
        used + (total / d as u128) as u64
    }

    /// Advance by counter edges; returns whether any wrap occurred.
    fn advance_edges(&mut self, edges: u64) -> bool {
        if self.pending_top.is_some() {
            let first = self.edges_to_wrap();
            if edges >= first {
                self.advance_periods(first);
                self.latch_top();
                self.advance_periods(edges - first);
                return true;
            }
        }
        self.advance_periods(edges)
    }
    fn advance_periods(&mut self, edges: u64) -> bool {
        if edges == 0 {
            return false;
        }
        let top = self.top as u64;
        let ctr = self.ctr as u64;
        if !self.ph_correct() {
            let first = if ctr >= top { 1 } else { top - ctr + 1 };
            if edges < first {
                self.ctr = (ctr + edges) as u16;
                return false;
            }
            self.ctr = ((edges - first) % (top + 1)) as u16;
            return true;
        }
        if top == 0 {
            self.ctr = 0;
            self.counting_down = false;
            return true;
        }
        let first = if self.counting_down && ctr == 0 {
            1
        } else if self.counting_down || ctr >= top {
            ctr
        } else {
            2 * top - ctr
        };
        if edges < first {
            if self.counting_down || ctr >= top {
                self.ctr = (ctr - edges) as u16;
                self.counting_down = true;
            } else if edges < top - ctr {
                self.ctr = (ctr + edges) as u16;
            } else {
                self.ctr = (2 * top - ctr - edges) as u16;
                self.counting_down = true;
            }
            return false;
        }
        let pos = (edges - first) % (2 * top);
        if pos == 0 {
            self.ctr = 0;
            self.counting_down = false;
        } else if pos < top {
            self.ctr = pos as u16;
            self.counting_down = false;
        } else {
            self.ctr = (2 * top - pos) as u16;
            self.counting_down = true;
        }
        true
    }

    /// Counter edges until the next wrap.
    fn edges_to_wrap(&self) -> u64 {
        let top = self.top as u64;
        let ctr = self.ctr as u64;
        if !self.ph_correct() {
            if ctr >= top { 1 } else { top - ctr + 1 }
        } else if top == 0 || self.counting_down && ctr == 0 {
            1
        } else if self.counting_down || ctr >= top {
            ctr
        } else {
            2 * top - ctr
        }
    }

    /// Earliest resolved output transition in counter edges, for one channel.
    fn edges_to_flip(&self, cc: u16) -> Option<u64> {
        let top = self.top as u64;
        let ctr = self.ctr as u64;
        let cc = cc as u64;
        if cc == 0 || cc > top || top == 0 {
            return None;
        }
        if !self.ph_correct() {
            let threshold = if ctr < cc { Some(cc - ctr) } else { None };
            let wrap = self.edges_to_wrap();
            return Some(threshold.map_or(wrap, |n| n.min(wrap)));
        }
        if self.counting_down {
            if ctr >= cc {
                Some(ctr - cc + 1)
            } else {
                Some(ctr + cc)
            }
        } else if ctr < cc {
            Some(cc - ctr)
        } else {
            Some(2 * top - ctr - cc + 1)
        }
    }
}

impl Default for Pwm {
    fn default() -> Self {
        Self::new()
    }
}

impl Pwm {
    /// Rebuild exact scheduler masks from the restored slice registers.
    pub fn restore_caches(&mut self) {
        self.refresh_masks();
    }

    pub fn new() -> Self {
        Self::with_layout(PwmLayout::RP2040)
    }

    pub fn with_layout(layout: PwmLayout) -> Self {
        Self {
            layout,
            slices: std::array::from_fn(|_| Slice::new()),
            enabled_mask: 0,
            stepping_mask: 0,
            b_pin_mask: 0,
            intr: 0,
            wraps: 0,
            inte: [0; 2],
            intf: [0; 2],
            lazy_anchor: None,
        }
    }

    /// Map a register offset to (slice index, register-within-slice) for the
    /// per-slice register bank (below the layout's global registers).
    fn slice_reg(&self, offset: u32) -> Option<(usize, u32)> {
        if offset >= self.layout.global_base() {
            return None;
        }
        let slice = (offset / 0x14) as usize;
        let reg = offset % 0x14;
        if slice < self.layout.num_slices() {
            Some((slice, reg))
        } else {
            None
        }
    }

    /// Non-destructive debug read (no side effects). Mirrors [`Pwm::read`].
    pub fn debug_read(&self, offset: u32) -> u32 {
        self.read(offset)
    }

    /// Read a PWM register. `offset` is relative to the PWM base.
    pub fn read(&self, offset: u32) -> u32 {
        if let Some((slice, reg)) = self.slice_reg(offset) {
            let s = &self.slices[slice];
            return match reg {
                0x00 => s.csr & CSR_WRITE_MASK,
                0x04 => s.div & 0xFFF,
                0x08 => s.ctr as u32,
                0x0C => s.cc,
                0x10 => s.pending_top.unwrap_or(s.top) as u32,
                _ => 0,
            };
        }
        match offset.wrapping_sub(self.layout.global_base()) {
            0x00 => self.en_register(),
            0x04 => self.intr as u32,
            0x08 => self.inte[0] as u32,
            0x0c => self.intf[0] as u32,
            0x10 => self.ints(0) as u32,
            0x14 if self.layout == PwmLayout::RP2350 => self.inte[1] as u32,
            0x18 if self.layout == PwmLayout::RP2350 => self.intf[1] as u32,
            0x1c if self.layout == PwmLayout::RP2350 => self.ints(1) as u32,
            _ => 0,
        }
    }

    /// Compute the global EN register from each slice's CSR.EN bit.
    fn en_register(&self) -> u32 {
        self.enabled_mask as u32
    }

    /// CSR is private to this module; refresh after either CSR write path.
    fn refresh_masks(&mut self) {
        let mut enabled = 0u16;
        let mut stepping = 0u16;
        let mut b_pin = 0u16;
        for (i, s) in self.slices[..self.layout.num_slices()].iter().enumerate() {
            if s.enabled() {
                let bit = 1 << i;
                enabled |= bit;
                if matches!(s.div_mode(), DivMode::FreeRunning | DivMode::BHigh) {
                    stepping |= bit;
                }
                if s.div_mode() != DivMode::FreeRunning {
                    b_pin |= bit;
                }
            }
        }
        self.enabled_mask = enabled;
        self.stepping_mask = stepping;
        self.b_pin_mask = b_pin;
    }

    /// Masked interrupt status: (INTR | INTF) & INTE.
    #[inline]
    fn ints(&self, bank: usize) -> u16 {
        (self.intr | self.intf[bank]) & self.inte[bank]
    }

    /// Write a PWM register.
    pub fn write(&mut self, offset: u32, value: u32) {
        if let Some((slice, reg)) = self.slice_reg(offset) {
            let s = &mut self.slices[slice];
            match reg {
                0x00 => {
                    let was_enabled = s.enabled();
                    s.csr = value & CSR_WRITE_MASK;
                    if !s.enabled() {
                        s.latch_top();
                    }
                    // Enabling a slice (re)starts its divider phase cleanly and
                    // resets the phase-correct direction. PH_ADV/PH_RET are
                    // one-shot retard/advance requests handled below.
                    if s.enabled() && !was_enabled {
                        s.frac_accum = 0;
                        s.counting_down = false;
                    }
                    // PH_ADV / PH_RET: single-step the counter phase by one.
                    // These are self-clearing on real hardware once applied.
                    if value & CSR_PH_ADV != 0 {
                        s.advance_counter();
                        s.csr &= !CSR_PH_ADV;
                    }
                    if value & CSR_PH_RET != 0 {
                        // Retard: step the counter back by one (wrapping).
                        if s.ctr == 0 {
                            s.ctr = s.top;
                        } else {
                            s.ctr -= 1;
                        }
                        s.csr &= !CSR_PH_RET;
                    }
                }
                0x04 => s.div = value & 0xFFF,
                0x08 => {
                    s.ctr = value as u16;
                    s.counting_down = false;
                }
                0x0C => s.cc = value,
                0x10 if s.enabled() => s.pending_top = Some(value as u16),
                0x10 => s.top = value as u16,
                _ => {}
            }
            if reg == 0x00 {
                self.refresh_masks();
            }
            return;
        }
        match offset.wrapping_sub(self.layout.global_base()) {
            0x00 => {
                for (i, s) in self.slices[..self.layout.num_slices()]
                    .iter_mut()
                    .enumerate()
                {
                    let want = value & (1 << i) != 0;
                    let was = s.enabled();
                    if want {
                        s.csr |= CSR_EN;
                        if !was {
                            s.frac_accum = 0;
                            s.counting_down = false;
                        }
                    } else {
                        s.csr &= !CSR_EN;
                        s.latch_top();
                    }
                }
                self.refresh_masks();
            }
            0x04 => self.intr &= !(value as u16),
            0x08 => self.inte[0] = value as u16 & self.layout.slice_mask(),
            0x0c => self.intf[0] = value as u16 & self.layout.slice_mask(),
            0x14 if self.layout == PwmLayout::RP2350 => {
                self.inte[1] = value as u16 & self.layout.slice_mask()
            }
            0x18 if self.layout == PwmLayout::RP2350 => {
                self.intf[1] = value as u16 & self.layout.slice_mask()
            }
            _ => {}
        }
    }

    /// Advance all enabled slices by one system-clock tick.
    ///
    /// This is the state-machine half of the design: it only touches the
    /// counter and the wrap interrupt. Output levels are derived on demand by
    /// the observation methods and are never produced here.
    ///
    /// - `FreeRunning`: counter advances on every divided clock edge.
    /// - `BHigh`: counter advances on the divided clock while the B-pin is
    ///   high (sampled from the level most recently provided to
    ///   [`Pwm::observe_b_pin`]).
    /// - `BRising` / `BFalling`: clock has no effect; the counter advances
    ///   on the corresponding B-pin transition inside `observe_b_pin`.
    ///
    /// Returns true if any slice raised a (newly enabled) wrap interrupt this
    /// tick, so the caller can settle PWM IRQ lines.
    pub fn step(&mut self) -> bool {
        let mut wrapped_enabled = false;
        let mut pending = self.stepping_mask;
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            let s = &mut self.slices[i];
            match s.div_mode() {
                DivMode::FreeRunning => {
                    if s.tick_divided() {
                        self.wraps |= 1 << i;
                        self.intr |= 1 << i;
                        if (self.inte[0] | self.inte[1]) & (1 << i) != 0 {
                            wrapped_enabled = true;
                        }
                    }
                }
                DivMode::BHigh => {
                    // Gated by B-pin level: divided clock only ticks while
                    // the most recent observed B-pin sample is high.
                    if s.b_pin_high && s.tick_divided() {
                        self.wraps |= 1 << i;
                        self.intr |= 1 << i;
                        if (self.inte[0] | self.inte[1]) & (1 << i) != 0 {
                            wrapped_enabled = true;
                        }
                    }
                }
                DivMode::BRising | DivMode::BFalling => {
                    // Edge-counted modes are driven entirely from `observe_b_pin`;
                    // the clock does not advance them here.
                }
            }
        }
        wrapped_enabled
    }

    /// Advance consecutive source-clock ticks with no intervening register or
    /// B-pin observations. Returns the OR of the corresponding `step` results.
    /// For DIV below 1.0, the emulator uses one edge per tick and keeps the
    /// fractional accumulator fixed. This is an emulator choice, unverified
    /// on hardware; the datasheet does not define it and the SDK avoids it.
    pub fn advance(&mut self, ticks: u64) -> bool {
        if ticks == 0 {
            return false;
        }
        let mut wrapped_enabled = false;
        let mut pending = self.stepping_mask;
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            let s = &mut self.slices[i];
            if s.div_mode() == DivMode::BHigh && !s.b_pin_high {
                continue;
            }
            let edges = s.divided_edges(ticks);
            if s.advance_edges(edges) {
                self.wraps |= 1 << i;
                self.intr |= 1 << i;
                wrapped_enabled |= (self.inte[0] | self.inte[1]) & (1 << i) != 0;
            }
        }
        wrapped_enabled
    }

    /// Record the first quiet source tick. `now - anchor` is the count of
    /// completed quiet ticks; the breaking tick belongs to the full tail.
    pub fn begin_lazy(&mut self, now: u64) {
        debug_assert!(self.lazy_anchor.is_none());
        self.lazy_anchor = Some(now);
    }

    /// Materialize `now - anchor` completed quiet ticks before CPU or DMA access.
    /// RP2040 passes its pre-increment tick; RP2350 passes its incremented
    /// tick minus one when the full tail will step the instruction tick.
    #[inline]
    pub fn sync_lazy(&mut self, now: u64) {
        if self.lazy_anchor.is_some() {
            self.catch_up(now);
        }
    }

    /// Materialize completed quiet ticks through `now`, then clear the anchor.
    /// The caller steps the breaking tick separately; RP2350 full tails pass
    /// `current_tick - 1` after incrementing, while RP2040 passes `current_tick`.
    #[inline]
    pub fn end_lazy(&mut self, now: u64) {
        if self.lazy_anchor.is_some() {
            self.catch_up(now);
            self.lazy_anchor = None;
        }
    }

    /// Keep bulk advancement out of bus paths and full tick tails.
    #[cold]
    #[inline(never)]
    fn catch_up(&mut self, now: u64) {
        if let Some(anchor) = self.lazy_anchor {
            debug_assert!(now >= anchor);
            self.advance(now - anchor);
            // A quiet window ends before any wrap that DMA can consume.
            self.wraps = 0;
            self.lazy_anchor = Some(now);
        }
    }

    /// Whether a quiet window has an anchor awaiting materialization.
    pub fn is_lazy(&self) -> bool {
        self.lazy_anchor.is_some()
    }

    /// Whether any enabled slice needs per-tick B-pin samples, which forbids
    /// a lazy quiet window.
    pub fn has_enabled_b_pin_divmode(&self) -> bool {
        self.b_pin_mask != 0
    }

    /// Debug-only pad state after `now - anchor` completed quiet ticks.
    #[cfg(debug_assertions)]
    pub fn lazy_outputs_at(&self, now: u64) -> (u64, u64) {
        let mut pwm = self.clone();
        pwm.sync_lazy(now);
        pwm.gpio_outputs_rp2350()
    }

    /// First future source tick that can raise an enabled wrap IRQ or change
    /// the level of a PWM-routed output. The tick is one-based.
    pub fn next_event(&self, pwm_pins: u64) -> Option<u64> {
        self.next_event_with_dma(0, pwm_pins)
    }
    pub fn take_wraps(&mut self) -> u16 {
        std::mem::take(&mut self.wraps)
    }
    pub fn next_event_with_dma(&self, dma: u16, pwm_pins: u64) -> Option<u64> {
        if self.enabled_mask == 0 {
            return None;
        }
        let mut earliest = None;
        let irq = dma | self.inte[0] | self.inte[1];
        for i in 0..self.layout.num_slices() {
            let s = &self.slices[i];
            if !s.enabled() {
                continue;
            }
            if s.div_mode() != DivMode::FreeRunning {
                return Some(1);
            }
            // Each pair of bits is A/B; both banks alias the same slice.
            let channels = if i < 8 {
                let p = 2 * i;
                let pins = if self.layout == PwmLayout::RP2040 {
                    pwm_pins & ((1u64 << 30) - 1)
                } else {
                    pwm_pins
                };
                ((pins >> p) | (pins >> (p + 16))) as u8 & 3
            } else {
                let p = 32 + 2 * (i - 8);
                ((pwm_pins >> p) | (pwm_pins >> (p + 8))) as u8 & 3
            };
            if channels == 0 && irq & (1 << i) == 0 {
                continue;
            }
            // Written CTR or DIV values can temporarily lie outside a normal
            // period; a one-tick bound is safe until they converge.
            let d = s.div_fixed() as u64;
            if s.ctr > s.top
                || (s.ph_correct() && s.counting_down && s.ctr == 0)
                || (d > 16 && s.frac_accum as u64 >= d)
            {
                return Some(1);
            }
            let mut edges = if irq & (1 << i) != 0 || s.pending_top.is_some() {
                Some(s.edges_to_wrap())
            } else {
                None
            };
            if channels & 1 != 0
                && let Some(n) = s.edges_to_flip(s.cc_a())
            {
                edges = Some(edges.map_or(n, |e| e.min(n)));
            }
            if channels & 2 != 0
                && let Some(n) = s.edges_to_flip(s.cc_b())
            {
                edges = Some(edges.map_or(n, |e| e.min(n)));
            }
            if let Some(e) = edges {
                let n = if d < 16 || d == 16 && s.frac_accum >= 16 {
                    e
                } else {
                    ((e as u128 * d as u128).saturating_sub(s.frac_accum as u128)).div_ceil(16)
                        as u64
                }
                .max(1);
                earliest = Some(earliest.map_or(n, |old: u64| old.min(n)));
            }
        }
        earliest
    }

    /// Observe the current B-pin input level for the given slice. Must be
    /// called once per system tick (before [`Pwm::step`]) for any enabled
    /// slice configured to a B-pin driven DIVMODE. Free-running slices ignore
    /// the value; calling for them is a cheap no-op.
    ///
    /// In `BRising` / `BFalling` mode this is also where the counter actually
    /// advances: a 0->1 (resp. 1->0) transition relative to the previous
    /// observation steps the counter by one and may raise the wrap interrupt.
    ///
    /// Returns `true` if the counter actually advanced as a result of this
    /// observation. The SoC integration layer uses this to mark GPIO dirty so
    /// that PWM-driven output levels (which depend on the counter) are
    /// re-resolved on the same tick as the edge.
    pub fn observe_b_pin(&mut self, slice: usize, high: bool) -> bool {
        let Some(s) = self.slices.get_mut(slice) else {
            return false;
        };
        let prev = s.b_pin_high;
        s.b_pin_high = high;
        if !s.enabled() {
            return false;
        }
        let edge_rising = !prev && high;
        let edge_falling = prev && !high;
        let advance = match s.div_mode() {
            DivMode::BRising => edge_rising,
            DivMode::BFalling => edge_falling,
            _ => false,
        };
        if !advance {
            return false;
        }
        if s.advance_counter() {
            let bit = 1 << slice;
            self.wraps |= bit;
            self.intr |= bit;
        }
        true
    }

    /// Whether any slice is enabled in free-running mode. Retained for
    /// callers that specifically care about clock-driven advancement (e.g.
    /// tests). Use [`Pwm::needs_stepping`] from the system scheduler.
    #[inline]
    pub fn has_free_running(&self) -> bool {
        self.slices
            .iter()
            .any(|s| s.enabled() && s.div_mode() == DivMode::FreeRunning)
    }

    /// Whether the PWM block needs to be stepped this system tick.
    ///
    /// Free-running slices always need stepping; B-pin gated slices need it
    /// too because their divided clock advances while the B pin is high.
    /// Pure edge-counted slices (`BRising` / `BFalling`) are driven
    /// exclusively through [`Pwm::observe_b_pin`] and do not require
    /// [`Pwm::step`].
    #[inline]
    pub fn needs_stepping(&self) -> bool {
        self.stepping_mask != 0
    }

    /// Whether any slice is enabled (in any DIVMODE). Used by the SoC to
    /// know whether to observe B-pin levels at all.
    #[inline]
    pub fn has_any_enabled(&self) -> bool {
        self.enabled_mask != 0
    }

    /// Returns the DIVMODE of a slice as a raw 2-bit value (0..=3). Used by
    /// the SoC integration layer to skip B-pin observation for free-running
    /// slices.
    #[inline]
    pub fn slice_divmode_raw(&self, slice: usize) -> u8 {
        self.slices
            .get(slice)
            .map(|s| ((s.csr & CSR_DIVMODE_MASK) >> CSR_DIVMODE_SHIFT) as u8)
            .unwrap_or(0)
    }

    /// Returns whether a slice is enabled (CSR.EN).
    #[inline]
    pub fn slice_enabled(&self, slice: usize) -> bool {
        slice < self.layout.num_slices() && self.enabled_mask & (1 << slice) != 0
    }

    /// Returns true if any interrupt enable or force bit is set. When false,
    /// INTS is guaranteed 0 and the system can skip PWM IRQ settling.
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.inte != [0; 2] || self.intf != [0; 2]
    }

    pub fn num_slices(&self) -> usize {
        self.layout.num_slices()
    }

    /// Level of PWM_IRQ_WRAP_`bank`; RP2040 has only bank 0.
    pub fn irq_line(&self, bank: usize) -> bool {
        let banks = match self.layout {
            PwmLayout::RP2040 => 1,
            PwmLayout::RP2350 => 2,
        };
        bank < banks && self.ints(bank) != 0
    }

    /// Next tick at which any clock-advanced slice produces a counter edge,
    /// relative to `tick`. Returns `Some(tick + delta)`.
    ///
    /// Covers `FreeRunning` and `BHigh` slices. `BHigh` slices are reported
    /// at the divided cadence regardless of the current B-pin level — the
    /// scheduler does not know when the B pin will go high, so it conservatively
    /// schedules at the gated cadence; if B is low at step time, `step()`
    /// is a no-op for that slice. Pure edge-counted slices contribute no
    /// scheduling pressure (they advance from `observe_b_pin`).
    pub fn next_due(&self, tick: Tick) -> Option<Tick> {
        let mut earliest: Option<u64> = None;
        for s in self.slices[..self.layout.num_slices()].iter() {
            if !s.enabled() || !matches!(s.div_mode(), DivMode::FreeRunning | DivMode::BHigh) {
                continue;
            }
            // Source-clock ticks until the next counter edge: ceil over the
            // remaining fractional accumulator.
            let div = s.div_fixed() as u64;
            let accum = s.frac_accum as u64;
            // After `n` source ticks, accum becomes accum + 16*n; edge when it
            // reaches div. Solve for the smallest n >= 1.
            let needed = div.saturating_sub(accum);
            let n = needed.div_ceil(16).max(1);
            earliest = Some(match earliest {
                Some(e) => e.min(n),
                None => n,
            });
        }
        earliest.map(|n| Tick(tick.0 + n))
    }

    // --- Observation / output generation (separated from the state machine) ---

    /// Resolved A output level for a slice (includes A_INV).
    pub fn output_a(&self, slice: usize) -> bool {
        self.slices
            .get(slice)
            .map(|s| s.enabled() && s.output_a())
            .unwrap_or(false)
    }

    /// Resolved B output level for a slice (includes B_INV).
    pub fn output_b(&self, slice: usize) -> bool {
        self.slices
            .get(slice)
            .map(|s| s.enabled() && s.output_b())
            .unwrap_or(false)
    }

    /// PWM output and drive masks for RP2350 GPIO0..47.
    pub fn gpio_outputs_rp2350(&self) -> (u64, u64) {
        let mut out = 0u64;
        let mut oe = 0u64;
        for pin in 0..48u32 {
            let slice = if pin < 32 {
                ((pin >> 1) & 7) as usize
            } else {
                (8 + ((pin >> 1) & 3)) as usize
            };
            if !self.slice_enabled(slice) {
                continue;
            }
            if pin & 1 != 0 && self.slice_divmode_raw(slice) != 0 {
                continue;
            }
            let level = if pin & 1 == 0 {
                self.output_a(slice)
            } else {
                self.output_b(slice)
            };
            oe |= 1u64 << pin;
            if level {
                out |= 1u64 << pin;
            }
        }
        (out, oe)
    }

    /// Current counter value of a slice (observation helper for tests / UI).
    pub fn counter(&self, slice: usize) -> u16 {
        self.slices.get(slice).map(|s| s.ctr).unwrap_or(0)
    }

    /// Compute PWM-driven GPIO output and output-enable masks.
    ///
    /// On RP2040, GPIO pin N maps to PWM slice `(N >> 1) & 7`, channel A if N is
    /// even and channel B if N is odd. The caller (GPIO resolution) only takes
    /// these bits for pins whose FUNCSEL selects PWM (func 4). RP2040 §4.5.2.4
    /// requires B to be an input when DIVMODE is nonzero.
    ///
    /// Returns `(out, oe)` where a set `oe` bit means PWM is actively driving.
    pub fn gpio_outputs(&self) -> (u32, u32) {
        if !self.has_any_enabled() {
            return (0, 0);
        }
        let mut out = 0u32;
        let mut oe = 0u32;
        for pin in 0..30u32 {
            let slice = ((pin >> 1) & 0x7) as usize;
            let s = &self.slices[slice];
            if self.enabled_mask & (1 << slice) == 0 {
                continue;
            }
            if pin & 1 != 0 && self.slice_divmode_raw(slice) != 0 {
                continue;
            }
            let level = if pin & 1 == 0 {
                s.output_a()
            } else {
                s.output_b()
            };
            oe |= 1 << pin;
            if level {
                out |= 1 << pin;
            }
        }
        (out, oe)
    }
}

impl mimop::state::RestoreState for Pwm {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn observed(p: &Pwm, pins: u64) -> u64 {
        let limit = if p.layout == PwmLayout::RP2040 {
            30
        } else {
            48
        };
        let mut levels = 0u64;
        for pin in 0..limit {
            if pins & (1u64 << pin) == 0 {
                continue;
            }
            let slice = if pin < 32 {
                ((pin >> 1) & 7) as usize
            } else {
                (8 + ((pin >> 1) & 3)) as usize
            };
            if pin & 1 == 0 {
                if p.output_a(slice) {
                    levels |= 1u64 << pin;
                }
            } else if p.slice_divmode_raw(slice) == 0 && p.output_b(slice) {
                levels |= 1u64 << pin;
            }
        }
        levels
    }

    fn oracle_event(p: &Pwm, pins: u64, horizon: u64) -> Option<u64> {
        let mut q = p.clone();
        let before = observed(&q, pins);
        for n in 1..=horizon {
            let wrapped_irq = q.step();
            if observed(&q, pins) != before || wrapped_irq {
                return Some(n);
            }
        }
        None
    }

    #[test]
    fn advance_large_periods_and_backlog() {
        for (top, div, ticks, phase) in [
            (0, 0x10, 200_000, false),
            (1, 0x18, 200_001, true),
            (0xffff, 0xfff, 200_003, false),
            (7, 0x01, 200_007, true),
        ] {
            let mut p = Pwm::new();
            p.write(TOP, top);
            p.write(DIV, 0xfff);
            p.write(CSR, CSR_EN | if phase { CSR_PH_CORRECT } else { 0 });
            for _ in 0..300 {
                p.step();
            }
            p.write(DIV, div);
            p.write(INTE, 1);
            let mut slow = p.clone();
            let fast_result = p.advance(ticks);
            let mut slow_result = false;
            for _ in 0..ticks {
                slow_result |= slow.step();
            }
            assert_eq!(format!("{p:?}"), format!("{slow:?}"));
            assert_eq!(fast_result, slow_result);
        }
    }

    #[test]
    fn advance_billion_ticks_closed_form() {
        let ticks = 1_000_000_000u64;
        let mut p = Pwm::new();
        p.write(TOP, 9);
        p.write(DIV, 0x18);
        p.write(INTE, 1);
        p.write(CSR, CSR_EN);
        assert!(p.advance(ticks));
        let edges = 16 * ticks / 24;
        assert_eq!(p.counter(0), (edges % 10) as u16);
        assert_eq!(p.slices[0].frac_accum, (16 * ticks % 24) as u32);
        assert_eq!(p.read(INTR) & 1, 1);

        p.write(DIV, 1);
        let accum = p.slices[0].frac_accum;
        p.advance(ticks);
        assert_eq!(p.counter(0), ((edges + ticks) % 10) as u16);
        assert_eq!(p.slices[0].frac_accum, accum);
    }

    #[test]
    fn next_event_boundary_cases() {
        for (layout, slice, pin, top, cc, ctr, csr, expected) in [
            (PwmLayout::RP2040, 0, 0, 9, 0, 0, CSR_EN, None),
            (PwmLayout::RP2040, 0, 0, 9, 10, 0, CSR_EN, None),
            (PwmLayout::RP2040, 0, 0, 9, 9, 0, CSR_EN, Some(9)),
            (PwmLayout::RP2040, 0, 0, 0, 1, 0, CSR_EN, None),
            (
                PwmLayout::RP2040,
                0,
                0,
                4,
                2,
                0,
                CSR_EN | CSR_PH_CORRECT,
                Some(2),
            ),
            (
                PwmLayout::RP2040,
                0,
                16,
                9,
                3,
                0,
                CSR_EN | CSR_A_INV,
                Some(3),
            ),
            (PwmLayout::RP2350, 8, 32, 9, 3, 0, CSR_EN, Some(3)),
            (PwmLayout::RP2350, 11, 46, 9, 3, 0, CSR_EN, Some(3)),
        ] {
            let mut p = Pwm::with_layout(layout);
            p.write(slice_off(slice, TOP), top);
            p.write(slice_off(slice, CC), cc);
            p.write(slice_off(slice, CTR), ctr);
            p.write(slice_off(slice, CSR), csr);
            assert_eq!(
                p.next_event(1u64 << pin),
                expected,
                "{layout:?} {slice} {pin}"
            );
        }
        let mut p = Pwm::with_layout(PwmLayout::RP2350);
        p.write(slice_off(11, TOP), 4);
        p.write(0x104, 1 << 11);
        p.write(slice_off(11, CSR), CSR_EN);
        assert_eq!(p.next_event(0), Some(5));
        p.write(
            slice_off(11, CSR),
            CSR_EN | CSR_B_INV | (1 << CSR_DIVMODE_SHIFT),
        );
        assert_eq!(p.gpio_outputs_rp2350().1 & (1u64 << 47), 0);
        assert_eq!(p.next_event(1u64 << 47), Some(1));
        let mut alias = Pwm::new();
        alias.write(slice_off(6, TOP), 9);
        alias.write(slice_off(6, CC), 3 << 16);
        alias.write(slice_off(6, CSR), CSR_EN | CSR_B_INV);
        assert_eq!(alias.next_event(1u64 << 29), Some(3));
        let mut down = Pwm::new();
        down.write(TOP, 4);
        down.write(CC, 2);
        down.write(CSR, CSR_EN | CSR_PH_CORRECT);
        for _ in 0..5 {
            down.step();
        }
        assert_eq!(down.counter(0), 3);
        assert_eq!(down.next_event(1), Some(2));
    }

    #[test]
    fn phase_correct_bottom_strobes_and_subunit_divider_sequences() {
        let mut p = Pwm::new();
        p.write(TOP, 2);
        p.write(INTE, 1);
        p.write(CSR, CSR_EN | CSR_PH_CORRECT);
        for expected in [1, 2, 1] {
            assert!(!p.step());
            assert_eq!(p.read(CTR), expected);
        }
        p.write(CSR, CSR_EN | CSR_PH_CORRECT | CSR_PH_RET);
        assert_eq!(p.read(CTR), 0);
        assert!(p.step());
        assert_eq!((p.read(CTR), p.read(INTR)), (0, 1));

        let mut q = Pwm::new();
        q.write(TOP, 1);
        q.write(INTE, 1);
        q.write(CSR, CSR_EN | CSR_PH_CORRECT);
        q.write(CTR, 1);
        assert!(q.step());
        assert_eq!((q.read(CTR), q.read(INTR)), (0, 1));

        let mut r = Pwm::new();
        r.write(TOP, 2);
        r.write(DIV, 1);
        r.write(INTE, 1);
        r.write(CSR, CSR_EN);
        // DIV below 1.0 is an emulator choice; hardware behavior is unverified.
        for (ctr, intr, wrap) in [(1, 0, false), (2, 0, false), (0, 1, true), (1, 1, false)] {
            assert_eq!(r.step(), wrap);
            assert_eq!((r.read(CTR), r.read(INTR)), (ctr, intr));
            assert_eq!(r.slices[0].frac_accum, 0);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]
        #[test]
        fn interleaved_advance_and_writes(
            layout_bit in any::<bool>(), seed in any::<u64>(),
            ops in prop::collection::vec((0u8..13, any::<u32>(), 0u8..12, 0u8..16), 1..30)
        ) {
            let layout = if layout_bit { PwmLayout::RP2350 } else { PwmLayout::RP2040 };
            let mut fast = Pwm::with_layout(layout);
            let mut slow = fast.clone();
            let base = layout.global_base();
            for (kind, value, slice_seed, run) in ops {
                let slice = slice_seed as usize % fast.num_slices();
                let offset = slice_off(slice as u32, 0);
                let reg = match kind {
                    0 => base, 1 => offset, 2 => offset, 3 => offset,
                    4 => offset + DIV, 5 => offset + CTR, 6 => offset + TOP,
                    7 => offset + CC, 8 => base + 8, 9 => base + 12,
                    10 => base + 0x14, 11 => base + 0x18, _ => base + 4,
                };
                let write_value = match kind {
                    1 => value & !CSR_EN, 2 => value | CSR_EN | CSR_PH_ADV,
                    3 => value | CSR_EN | CSR_PH_RET, _ => value,
                };
                fast.write(reg, write_value);
                slow.write(reg, write_value);
                let ticks = (run as u64 + seed % 3) % 18;
                let got = fast.advance(ticks);
                let mut expected = false;
                for _ in 0..ticks { expected |= slow.step(); }
                prop_assert_eq!(got, expected);
                prop_assert_eq!(format!("{fast:?}"), format!("{slow:?}"));
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]
        #[test]
        fn next_event_sound_for_written_noncanonical_states(
            layout_bit in any::<bool>(), slice_seed in 0u8..12, top in 0u16..20,
            ctr in 0u16..40, cc in any::<u32>(), div in 0u32..80,
            old_div in 16u32..128, warm in 0usize..16, csr in 0u32..16,
            strobe in 0u8..3, pins in any::<u64>(), irq in any::<u16>()
        ) {
            let layout = if layout_bit { PwmLayout::RP2350 } else { PwmLayout::RP2040 };
            let mut p = Pwm::with_layout(layout);
            let slice = slice_seed as usize % p.num_slices();
            let off = slice_off(slice as u32, 0);
            p.write(off + TOP, top as u32);
            p.write(off + CC, cc);
            p.write(off + DIV, old_div);
            p.write(off, csr | CSR_EN);
            for _ in 0..warm { p.step(); }
            p.write(off + CTR, ctr as u32);
            p.write(off, csr | CSR_EN | match strobe { 1 => CSR_PH_ADV, 2 => CSR_PH_RET, _ => 0 });
            p.write(off + DIV, div);
            p.write(layout.global_base() + 8, irq as u32);
            if layout_bit { p.write(layout.global_base() + 0x14, irq.rotate_left(3) as u32); }
            let pins = pins & if layout_bit { (1u64 << 48) - 1 } else { (1u64 << 30) - 1 };
            let prediction = p.next_event(pins);
            let actual = oracle_event(&p, pins, 256);
            if let (Some(pred), Some(first)) = (prediction, actual) {
                prop_assert!(pred <= first, "pred {pred} actual {first}");
            }
            if let Some(pred) = prediction {
                let before = observed(&p, pins);
                let mut q = p.clone();
                prop_assert!(!q.advance(pred.saturating_sub(1)));
                prop_assert_eq!(observed(&q, pins), before);
            } else {
                prop_assert_eq!(actual, None);
            }
        }
    }

    #[test]
    fn dma_wrap_uses_active_top_until_period_end() {
        // RP2040 §4.5.2.7. EN starts both slices on the same edge.
        let mut p = Pwm::new();
        p.write(16, 3);
        p.write(0x14 + 16, 0);
        p.write(0xa0, 3);
        p.write(16, 1);
        assert_eq!(p.read(16), 1);
        for tick in 1..=8 {
            p.step();
            assert_eq!(
                p.take_wraps(),
                if matches!(tick, 4 | 6 | 8) { 3 } else { 2 }
            );
        }
    }
    #[test]
    fn phase_correct_written_top_one_matches_bulk() {
        let mut p = Pwm::new();
        p.write(TOP, 1);
        p.write(CSR, CSR_EN | CSR_PH_CORRECT);
        p.write(CTR, 1);
        p.write(INTE, 1);
        let mut slow = p.clone();
        assert!(p.advance(11));
        let mut wrapped = false;
        for _ in 0..11 {
            wrapped |= slow.step();
        }
        assert!(wrapped);
        assert_eq!(format!("{p:?}"), format!("{slow:?}"));
    }

    #[test]
    fn phase_correct_retarded_bottom_matches_bulk() {
        let mut p = Pwm::new();
        p.write(TOP, 2);
        p.write(CSR, CSR_EN | CSR_PH_CORRECT);
        for _ in 0..3 {
            p.step();
        }
        p.write(CSR, CSR_EN | CSR_PH_CORRECT | CSR_PH_RET);
        assert_eq!(p.counter(0), 0);
        let mut slow = p.clone();
        p.advance(11);
        for _ in 0..11 {
            slow.step();
        }
        assert_eq!(format!("{p:?}"), format!("{slow:?}"));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]
        #[test]
        fn advance_matches_steps(
            layout_bit in any::<bool>(), slice_seed in 0u8..12, csr in 0u32..256,
            div in 0u32..4096, rewrite in 0u32..4096, ctr in any::<u16>(),
            top in prop_oneof![Just(0u16), Just(1), Just(0xffff), 2u16..32],
            cc in any::<u32>(), warm in 0usize..90, ticks in 0usize..3000,
            gate in any::<bool>(), irq in any::<u16>(), force in any::<u16>(),
            en_mask in any::<u16>(),
        ) {
            let layout = if layout_bit { PwmLayout::RP2350 } else { PwmLayout::RP2040 };
            let mut p = Pwm::with_layout(layout);
            let slice = (slice_seed as usize % p.num_slices()) as u32;
            p.write(slice_off(slice, TOP), top as u32);
            p.write(slice_off(slice, CTR), ctr as u32);
            p.write(slice_off(slice, CC), cc);
            p.write(slice_off(slice, DIV), div);
            p.write(slice_off(slice, CSR), csr | CSR_EN);
            p.observe_b_pin(slice as usize, gate);
            let base = layout.global_base();
            p.write(base, (en_mask | (1 << slice)) as u32);
            p.write(base + 8, irq as u32);
            p.write(base + 12, force as u32);
            if layout_bit {
                p.write(base + 0x14, (irq.rotate_left(3)) as u32);
                p.write(base + 0x18, (force.rotate_left(5)) as u32);
            }
            for _ in 0..warm { p.step(); }
            p.write(slice_off(slice, DIV), rewrite);
            let mut slow = p.clone();
            let got = p.advance(ticks as u64);
            let mut expected = false;
            for _ in 0..ticks { expected |= slow.step(); }
            prop_assert_eq!(got, expected);
            prop_assert_eq!(format!("{p:?}"), format!("{slow:?}"));
        }

        #[test]
        fn next_event_matches_step_oracle(
            layout_bit in any::<bool>(), slice_seed in 0u8..12, phase in any::<bool>(),
            top in 1u16..16, cc_a in 0u16..20, cc_b in 0u16..20,
            ctr_seed in 0u16..16, div in 16u32..96, accum_ticks in 0usize..15,
            pins in any::<u64>(), irq in any::<bool>(), inv in any::<bool>(),
        ) {
            let layout = if layout_bit { PwmLayout::RP2350 } else { PwmLayout::RP2040 };
            let mut p = Pwm::with_layout(layout);
            let slice = (slice_seed as usize % p.num_slices()) as u32;
            p.write(slice_off(slice, TOP), top as u32);
            p.write(slice_off(slice, CC), cc_a as u32 | ((cc_b as u32) << 16));
            p.write(slice_off(slice, DIV), div);
            p.write(slice_off(slice, CSR), CSR_EN | if phase { CSR_PH_CORRECT } else { 0 } | if inv { CSR_A_INV | CSR_B_INV } else { 0 });
            let initial_ctr = if phase { ctr_seed % top } else { ctr_seed % (top + 1) };
            p.write(slice_off(slice, CTR), initial_ctr as u32);
            for _ in 0..accum_ticks { p.step(); }
            if irq { p.write(layout.global_base() + 8, 1 << slice); }
            let pins = pins & if layout_bit { (1u64 << 48) - 1 } else { (1u64 << 30) - 1 };
            let predicted = p.next_event(pins);
            let actual = oracle_event(&p, pins, 1024);
            prop_assert_eq!(predicted, actual);
        }
    }

    #[test]
    fn rp2350_slice_and_global_register_map() {
        let mut pwm = Pwm::with_layout(PwmLayout::RP2350);
        assert_eq!(pwm.num_slices(), 12);
        for slice in 8..12 {
            pwm.write(slice_off(slice, TOP), 10 + slice);
            assert_eq!(pwm.read(slice_off(slice, TOP)), 10 + slice);
        }
        pwm.write(0xa0, 1);
        assert_eq!(pwm.read(0xa0), 1);
        assert_eq!(pwm.read(0xf0), 1 << 8);
        pwm.write(0xf0, 0xfff);
        assert_eq!(pwm.read(0xf0), 0xfff);
        pwm.write(0xf8, 1 << 11);
        pwm.write(0x104, 1 << 10);
        assert_eq!(pwm.read(0xf8), 1 << 11);
        assert_eq!(pwm.read(0x104), 1 << 10);
    }

    #[test]
    fn rp2350_interrupt_banks_and_w1c() {
        let mut pwm = Pwm::with_layout(PwmLayout::RP2350);
        pwm.write(slice_off(11, TOP), 0);
        pwm.write(0xf0, 1 << 11);
        assert!(!pwm.step());
        assert_eq!(pwm.read(0xf4), 1 << 11);
        assert!(!pwm.irq_line(0));
        assert!(!pwm.irq_line(1));
        pwm.write(0x104, 1 << 11);
        assert!(pwm.has_irq_enabled());
        assert!(pwm.irq_line(1));
        assert_eq!(pwm.read(0x10c), 1 << 11);
        assert_eq!(pwm.read(0x100), 0);
        pwm.write(0xf4, 1 << 11);
        assert_eq!(pwm.read(0xf4), 0);
        assert!(!pwm.irq_line(1));
        pwm.write(0xfc, 1 << 10);
        pwm.write(0x108, 1 << 11);
        assert_eq!(pwm.read(0x100), 0);
        assert_eq!(pwm.read(0x10c), 1 << 11);
        pwm.write(0xf8, 1 << 10);
        assert_eq!(pwm.read(0x100), 1 << 10);
        assert!(!pwm.irq_line(2));
    }

    #[test]
    fn rp2350_gpio_mapping() {
        let mut pwm = Pwm::with_layout(PwmLayout::RP2350);
        for slice in 0..12 {
            pwm.write(slice_off(slice, CC), 1 | (1 << 16));
        }
        pwm.write(0xf0, 0xfff);
        let (out, oe) = pwm.gpio_outputs_rp2350();
        for pin in [0, 1, 16, 31, 32, 39, 40, 47] {
            assert_ne!(out & (1u64 << pin), 0);
            assert_ne!(oe & (1u64 << pin), 0);
        }
        pwm.write(0xf0, 0);
        assert_eq!(pwm.gpio_outputs_rp2350(), (0, 0));
    }

    #[test]
    fn rp2350_gpio_pins_select_expected_slices() {
        for (pin, slice) in [
            (0, 0),
            (1, 0),
            (16, 0),
            (31, 7),
            (32, 8),
            (39, 11),
            (40, 8),
            (47, 11),
        ] {
            let mut pwm = Pwm::with_layout(PwmLayout::RP2350);
            pwm.write(slice_off(slice, CC), 1 | (1 << 16));
            pwm.write(0xf0, 1 << slice);
            let (out, oe) = pwm.gpio_outputs_rp2350();
            assert_ne!(out & (1u64 << pin), 0, "pin {pin}");
            assert_ne!(oe & (1u64 << pin), 0, "pin {pin}");
        }
    }

    // Register offsets for slice 0.
    const CSR: u32 = 0x00;
    const DIV: u32 = 0x04;
    const CTR: u32 = 0x08;
    const CC: u32 = 0x0C;
    const TOP: u32 = 0x10;
    const EN: u32 = 0xA0;
    const INTR: u32 = 0xA4;
    const INTE: u32 = 0xA8;
    const INTF: u32 = 0xAC;
    const INTS: u32 = 0xB0;

    fn slice_off(slice: u32, reg: u32) -> u32 {
        slice * 0x14 + reg
    }

    #[test]
    fn reset_values() {
        let pwm = Pwm::new();
        for i in 0..NUM_SLICES as u32 {
            assert_eq!(pwm.read(slice_off(i, CSR)), 0, "CSR reset 0");
            assert_eq!(pwm.read(slice_off(i, DIV)), 0x10, "DIV reset 1.0 (0x10)");
            assert_eq!(pwm.read(slice_off(i, CTR)), 0, "CTR reset 0");
            assert_eq!(pwm.read(slice_off(i, CC)), 0, "CC reset 0");
            assert_eq!(pwm.read(slice_off(i, TOP)), 0xFFFF, "TOP reset 0xFFFF");
        }
        assert_eq!(pwm.read(EN), 0);
        assert_eq!(pwm.read(INTR), 0);
        assert_eq!(pwm.read(INTE), 0);
    }

    #[test]
    fn csr_write_masks_reserved_bits() {
        let mut pwm = Pwm::new();
        pwm.write(CSR, 0xFFFF_FFFF);
        // Only bits [7:0] are defined. PH_ADV/PH_RET (bits 7,6) self-clear
        // after applying their one-shot effect, so the persisted CSR keeps
        // just the configuration bits [5:0].
        assert_eq!(pwm.read(CSR), 0x3F, "only config bits [5:0] persist");
    }

    #[test]
    fn register_independence_per_slice() {
        let mut pwm = Pwm::new();
        pwm.write(slice_off(0, TOP), 100);
        pwm.write(slice_off(3, TOP), 999);
        assert_eq!(pwm.read(slice_off(0, TOP)), 100);
        assert_eq!(pwm.read(slice_off(3, TOP)), 999);
        assert_eq!(
            pwm.read(slice_off(1, TOP)),
            0xFFFF,
            "untouched slice default"
        );
    }

    /// With DIV=1.0 and TOP=N, a free-running slice wraps every (N+1) ticks.
    #[test]
    fn wrap_period_div1() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 3); // counts 0,1,2,3 -> wrap (period 4)
        pwm.write(CSR, CSR_EN);

        //Three advances 0->1->2->3, no wrap.
        for expected in 1..=3u16 {
            assert!(!pwm.step(), "no wrap mid-count");
            assert_eq!(pwm.counter(0), expected);
        }
        // 4th step wraps to 0. step() returns false because INTE is off (no
        // enabled wrap), but the raw interrupt latches regardless.
        assert!(!pwm.step(), "INTE off: step reports no enabled wrap");
        assert_eq!(pwm.counter(0), 0, "wrapped to 0 after TOP");
        assert_eq!(pwm.read(INTR) & 1, 1, "wrap raised raw interrupt");
    }

    /// Verify wrap period over multiple cycles with DIV=1.0. With INTE on,
    /// step() reports an enabled wrap on each period boundary.
    #[test]
    fn wrap_period_repeats() {
        let mut pwm = Pwm::new();
        let top = 9u16; // period = 10 ticks
        pwm.write(TOP, top as u32);
        pwm.write(INTE, 1);
        pwm.write(CSR, CSR_EN);
        let mut wraps = 0;
        for _ in 0..30 {
            if pwm.step() {
                wraps += 1;
                pwm.write(INTR, 1); // clear so the next wrap re-reports
            }
        }
        assert_eq!(wraps, 3, "30 ticks / period 10 = 3 wraps");
        // Counter after 30 ticks: 30 % 10 == 0.
        assert_eq!(pwm.counter(0), 0);
    }

    /// DIV scales the wrap period. DIV=2.0 means 2 sys-ticks per counter edge.
    #[test]
    fn divider_scales_period() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 1); // period = 2 counter edges
        pwm.write(DIV, 0x20); // 2.0 in 8.4 fixed point
        pwm.write(CSR, CSR_EN);

        // 2 sys ticks per edge. After 1 tick: still 0 (no edge yet).
        assert!(!pwm.step());
        assert_eq!(pwm.counter(0), 0);
        // 2nd tick: one edge -> ctr=1.
        pwm.step();
        assert_eq!(pwm.counter(0), 1);
        // 3rd tick: no edge.
        pwm.step();
        assert_eq!(pwm.counter(0), 1);
        // 4th tick: edge -> wrap to 0.
        pwm.step();
        assert_eq!(pwm.counter(0), 0);
        assert_eq!(pwm.read(INTR) & 1, 1);
    }

    /// Fractional divider: DIV=1.5 (0x18) yields edges at an average cadence.
    #[test]
    fn fractional_divider() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0xFFFF);
        pwm.write(DIV, 0x18); // 1.5
        pwm.write(CSR, CSR_EN);
        // Over 30 sys ticks at 1.5/edge we expect 20 edges (30/1.5).
        let mut edges = 0u16;
        let start = pwm.counter(0);
        for _ in 0..30 {
            pwm.step();
        }
        edges += pwm.counter(0).wrapping_sub(start);
        assert_eq!(edges, 20, "1.5 divider over 30 ticks => 20 edges");
    }

    /// Output A is high while CTR < CC.A (duty = CC.A / (TOP+1)).
    #[test]
    fn output_a_duty() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 9); // period 10
        pwm.write(CC, 3); // A high for ctr in 0,1,2
        pwm.write(CSR, CSR_EN);

        // ctr=0,1,2 -> high; ctr=3..9 -> low.
        assert!(pwm.output_a(0), "ctr=0 high");
        for _ in 0..2 {
            pwm.step();
        }
        assert!(pwm.output_a(0), "ctr=2 still high");
        pwm.step(); // ctr=3
        assert!(!pwm.output_a(0), "ctr=3 low");
    }

    /// CC.B in the upper half-word controls channel B.
    #[test]
    fn output_b_duty() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 9);
        pwm.write(CC, 5 << 16); // B high for ctr 0..4
        pwm.write(CSR, CSR_EN);
        assert!(pwm.output_b(0), "ctr=0 B high");
        for _ in 0..5 {
            pwm.step();
        }
        // ctr=5 now, B should be low.
        assert!(!pwm.output_b(0), "ctr=5 B low");
    }

    /// A_INV flips the A output polarity.
    #[test]
    fn output_a_inverted() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 9);
        pwm.write(CC, 3);
        pwm.write(CSR, CSR_EN | CSR_A_INV);
        // ctr=0 would be high, inverted => low.
        assert!(!pwm.output_a(0), "ctr=0 inverted low");
        pwm.write(CTR, 5); // ctr=5 would be low, inverted => high
        assert!(pwm.output_a(0), "ctr=5 inverted high");
    }

    /// Disabled slice drives no output.
    #[test]
    fn disabled_slice_no_output() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 9);
        pwm.write(CC, 9); // would be high almost always
        // Not enabled.
        assert!(!pwm.output_a(0), "disabled => no drive");
        let (_, oe) = pwm.gpio_outputs();
        assert_eq!(oe, 0, "disabled slices drive no GPIO");
    }

    /// Wrap raises a raw interrupt; INTE gates the masked status (INTS).
    #[test]
    fn wrap_interrupt() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 1); // period 2
        pwm.write(INTE, 1); // enable slice 0 wrap IRQ
        pwm.write(CSR, CSR_EN);

        assert!(!pwm.step(), "first edge no wrap");
        assert_eq!(pwm.counter(0), 1);
        assert!(pwm.step(), "second edge wraps & IRQ enabled");
        assert_eq!(pwm.read(INTR) & 1, 1, "raw interrupt set");
        assert_eq!(pwm.read(INTS) & 1, 1, "masked status set");
    }

    #[test]
    fn intr_write_1_to_clear() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0);
        pwm.write(CSR, CSR_EN);
        pwm.step(); // TOP=0 wraps immediately
        assert_eq!(pwm.read(INTR) & 1, 1);
        pwm.write(INTR, 1); // W1C
        assert_eq!(pwm.read(INTR) & 1, 0, "raw interrupt cleared");
    }

    #[test]
    fn intf_forces_ints() {
        let mut pwm = Pwm::new();
        pwm.write(INTE, 1);
        pwm.write(INTF, 1);
        assert_eq!(pwm.read(INTS) & 1, 1, "forced interrupt visible in INTS");
        // INTF cleared => INTS clears too.
        pwm.write(INTF, 0);
        assert_eq!(pwm.read(INTS) & 1, 0);
    }

    #[test]
    fn ints_masked_by_inte() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0);
        pwm.write(CSR, CSR_EN);
        pwm.step(); // raw interrupt set, but INTE=0
        assert_eq!(pwm.read(INTR) & 1, 1);
        assert_eq!(pwm.read(INTS) & 1, 0, "masked out when INTE=0");
    }

    /// EN register starts all selected slices at once with aligned phase.
    #[test]
    fn en_register_simultaneous_start() {
        let mut pwm = Pwm::new();
        pwm.write(slice_off(0, TOP), 100);
        pwm.write(slice_off(1, TOP), 100);
        pwm.write(slice_off(0, DIV), 0x10);
        pwm.write(slice_off(1, DIV), 0x10);
        // Enable both via the global EN register.
        pwm.write(EN, 0b11);
        assert_eq!(pwm.read(EN), 0b11, "both slices enabled");

        // Step several ticks; counters must stay phase-aligned.
        for _ in 0..50 {
            pwm.step();
        }
        assert_eq!(
            pwm.counter(0),
            pwm.counter(1),
            "simultaneously-enabled slices stay in phase"
        );
        assert_eq!(pwm.counter(0), 50, "both advanced 50 edges at DIV=1.0");
    }

    #[test]
    fn en_register_mirrors_csr_en() {
        let mut pwm = Pwm::new();
        pwm.write(slice_off(2, CSR), CSR_EN);
        assert_eq!(
            pwm.read(EN) & (1 << 2),
            1 << 2,
            "CSR.EN reflected in EN reg"
        );
        pwm.write(EN, 0); // disable all
        assert_eq!(pwm.read(slice_off(2, CSR)) & CSR_EN, 0, "EN clears CSR.EN");
    }

    #[test]
    fn enabled_and_stepping_flags_follow_csr_and_en_writes() {
        fn check(pwm: &Pwm) {
            let enabled = pwm.slices.iter().any(Slice::enabled);
            let enabled_mask = pwm.slices.iter().enumerate().fold(0u16, |mask, (i, s)| {
                mask | if s.enabled() { 1 << i } else { 0 }
            });
            let stepping = pwm.slices.iter().any(|s| {
                s.enabled() && matches!(s.div_mode(), DivMode::FreeRunning | DivMode::BHigh)
            });
            let stepping_mask = pwm.slices.iter().enumerate().fold(0u16, |mask, (i, s)| {
                mask | if s.enabled()
                    && matches!(s.div_mode(), DivMode::FreeRunning | DivMode::BHigh)
                {
                    1 << i
                } else {
                    0
                }
            });
            assert_eq!(pwm.has_any_enabled(), enabled);
            assert_eq!(pwm.needs_stepping(), stepping);
            assert_eq!(pwm.read(EN), enabled_mask as u32);
            assert_eq!(pwm.enabled_mask, enabled_mask);
            assert_eq!(pwm.stepping_mask, stepping_mask);
            let b_pin_mask = pwm.slices.iter().enumerate().fold(0u16, |mask, (i, s)| {
                mask | if s.enabled() && s.div_mode() != DivMode::FreeRunning {
                    1 << i
                } else {
                    0
                }
            });
            assert_eq!(pwm.b_pin_mask, b_pin_mask);
            assert_eq!(pwm.has_enabled_b_pin_divmode(), b_pin_mask != 0);
        }

        let mut pwm = Pwm::new();
        check(&pwm);
        pwm.restore_caches();
        check(&pwm);
        for slice in 0..NUM_SLICES as u32 {
            for mode in 0..4 {
                pwm.write(slice_off(slice, CSR), CSR_EN | (mode << CSR_DIVMODE_SHIFT));
                check(&pwm);
                pwm.write(
                    slice_off(slice, CSR),
                    CSR_EN | (mode << CSR_DIVMODE_SHIFT) | CSR_PH_ADV | CSR_PH_RET,
                );
                check(&pwm);
                pwm.write(slice_off(slice, CSR), mode << CSR_DIVMODE_SHIFT);
                check(&pwm);
            }
        }
        for slice in 0..NUM_SLICES as u32 {
            pwm.write(slice_off(slice, CSR), (slice % 4) << CSR_DIVMODE_SHIFT);
        }
        for mask in [0x55, 0xaa, 0xff, 0x81, 0] {
            pwm.write(EN, mask);
            check(&pwm);
            assert_eq!(pwm.read(EN), mask);
        }
        // The SoC's atomic set/clear aliases read EN, modify bits, then write EN.
        pwm.write(EN, pwm.read(EN) | (1 << 1));
        check(&pwm);
        pwm.write(EN, pwm.read(EN) | (1 << 4));
        check(&pwm);
        pwm.write(EN, pwm.read(EN) & !(1 << 1));
        check(&pwm);
        pwm.write(slice_off(3, CSR), CSR_EN);
        check(&pwm);
        pwm.write(slice_off(3, CSR), 0);
        check(&pwm);
        pwm.write(slice_off(2, CSR), CSR_EN | (1 << CSR_DIVMODE_SHIFT));
        pwm.b_pin_mask = 0;
        pwm.restore_caches();
        check(&pwm);
    }

    /// Phase-correct mode: counter is symmetric (up then down), so the wrap
    /// period is 2*TOP and the counter is symmetric around TOP.
    #[test]
    fn phase_correct_symmetric_count() {
        let mut pwm = Pwm::new();
        let top = 4u16;
        pwm.write(TOP, top as u32);
        pwm.write(CSR, CSR_EN | CSR_PH_CORRECT);

        let mut seq = vec![pwm.counter(0)];
        // One full period in phase-correct mode takes 2*TOP edges.
        for _ in 0..(2 * top) {
            pwm.step();
            seq.push(pwm.counter(0));
        }
        // Expect up 0->4 then down 4->0.
        assert_eq!(seq, vec![0, 1, 2, 3, 4, 3, 2, 1, 0], "symmetric triangle");
    }

    /// Phase-correct wrap interrupt fires once per period (at the bottom).
    #[test]
    fn phase_correct_wrap_once_per_period() {
        let mut pwm = Pwm::new();
        let top = 3u16;
        pwm.write(TOP, top as u32);
        pwm.write(INTE, 1);
        pwm.write(CSR, CSR_EN | CSR_PH_CORRECT);

        let mut wraps = 0;
        // Period = 2*TOP = 6 edges. Run two full periods (12 edges).
        for _ in 0..(2 * top * 2) {
            if pwm.step() {
                wraps += 1;
                pwm.write(INTR, 1); // clear for next detection
            }
        }
        assert_eq!(wraps, 2, "exactly one wrap per phase-correct period");
    }

    /// next_due predicts the tick of the next counter edge.
    #[test]
    fn next_due_div1() {
        let pwm = {
            let mut p = Pwm::new();
            p.write(TOP, 100);
            p.write(CSR, CSR_EN);
            p
        };
        // DIV=1.0 => next edge in 1 tick.
        assert_eq!(pwm.next_due(Tick(0)), Some(Tick(1)));
    }

    #[test]
    fn next_due_div_scaled() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 100);
        pwm.write(DIV, 0x40); // 4.0
        pwm.write(CSR, CSR_EN);
        // First edge after 4 sys ticks.
        assert_eq!(pwm.next_due(Tick(10)), Some(Tick(14)));
    }

    #[test]
    fn next_due_none_when_nothing_running() {
        let pwm = Pwm::new();
        assert_eq!(pwm.next_due(Tick(0)), None);
        assert_eq!(pwm.next_due(Tick(1_000)), None);
    }

    #[test]
    fn has_free_running_reflects_enable() {
        let mut pwm = Pwm::new();
        assert!(!pwm.has_free_running());
        pwm.write(CSR, CSR_EN);
        assert!(pwm.has_free_running());
        // Gated mode (DIVMODE != free-running) does not need system stepping.
        pwm.write(CSR, CSR_EN | (1 << CSR_DIVMODE_SHIFT));
        assert!(!pwm.has_free_running());
    }

    /// GPIO output mapping: pin N -> slice (N>>1)&7, A if even / B if odd.
    #[test]
    fn gpio_output_mapping() {
        let mut pwm = Pwm::new();
        // Slice 0 drives GPIO0 (A) / GPIO1 (B).
        pwm.write(slice_off(0, TOP), 9);
        pwm.write(slice_off(0, CC), 5 | (5 << 16)); // A & B high for ctr<5
        pwm.write(slice_off(0, CSR), CSR_EN);
        let (out, oe) = pwm.gpio_outputs();
        assert_eq!(oe & 1, 1, "GPIO0 (slice0 A) driven");
        assert_eq!(oe & 2, 2, "GPIO1 (slice0 B) driven");
        assert_eq!(out & 1, 1, "GPIO0 high (ctr=0 < 5)");
        assert_eq!(out & 2, 2, "GPIO1 high");
        pwm.write(slice_off(0, CSR), CSR_EN | (1 << CSR_DIVMODE_SHIFT));
        let (_, oe) = pwm.gpio_outputs();
        assert_ne!(oe & 1, 0);
        assert_eq!(oe & 2, 0);

        // Slice 4 drives GPIO8/GPIO9.
        let slice_for_gpio8 = (8 >> 1) & 7;
        assert_eq!(slice_for_gpio8, 4);
    }

    #[test]
    fn b_input_modes_release_pwm_pins() {
        for mode in 0..4 {
            let mut rp2040 = Pwm::new();
            rp2040.write(CSR, CSR_EN | (mode << CSR_DIVMODE_SHIFT));
            let (_, oe) = rp2040.gpio_outputs();
            assert_ne!(oe & 1, 0);
            assert_eq!(oe & 2 != 0, mode == 0);
            assert_eq!(oe & (1 << 17) != 0, mode == 0);

            let mut rp2350 = Pwm::with_layout(PwmLayout::RP2350);
            rp2350.write(CSR, CSR_EN | (mode << CSR_DIVMODE_SHIFT));
            rp2350.write(slice_off(8, CSR), CSR_EN | (mode << CSR_DIVMODE_SHIFT));
            let (_, oe) = rp2350.gpio_outputs_rp2350();
            assert_ne!(oe & 1, 0);
            assert_eq!(oe & 2 != 0, mode == 0);
            assert_eq!(oe & (1 << 17) != 0, mode == 0);
            assert_ne!(oe & (1 << 32), 0);
            assert_eq!(oe & (1 << 33) != 0, mode == 0);
        }
    }

    #[test]
    fn ctr_write_resets_direction() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 10);
        pwm.write(CSR, CSR_EN | CSR_PH_CORRECT);
        // Drive into the down phase.
        for _ in 0..12 {
            pwm.step();
        }
        // Writing CTR resets to counting up.
        pwm.write(CTR, 3);
        assert_eq!(pwm.counter(0), 3);
        pwm.step();
        assert_eq!(pwm.counter(0), 4, "counts up after CTR write");
    }

    /// Regression: a guest can write any 16-bit value to CTR. Writing CTR >= TOP
    /// (here CTR=TOP=0xFFFF) resets the phase-correct direction to "counting up".
    /// The next phase-correct edge must NOT overflow `u16` (debug-build panic /
    /// release wrap to 0); instead the slice must turn around toward 0.
    #[test]
    fn phase_correct_ctr_at_top_no_overflow() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0xFFFF);
        pwm.write(CSR, CSR_EN | CSR_PH_CORRECT);
        // Force the counter to TOP while leaving direction = up.
        pwm.write(CTR, 0xFFFF);
        assert_eq!(pwm.counter(0), 0xFFFF);
        // This edge previously did `ctr += 1` on 0xFFFF and panicked.
        pwm.step();
        // CTR was already at TOP, so the slice turns around and counts down.
        assert_eq!(pwm.counter(0), 0xFFFE, "turned around toward 0");
        pwm.step();
        assert_eq!(pwm.counter(0), 0xFFFD, "still counting down");
    }

    /// Regression: a guest writing CTR strictly greater than TOP in phase-correct
    /// mode must also be safe (no overflow) and must converge toward 0.
    #[test]
    fn phase_correct_ctr_above_top_no_overflow() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 10);
        pwm.write(CSR, CSR_EN | CSR_PH_CORRECT);
        // CTR well above TOP, direction reset to "up" by the CTR write.
        pwm.write(CTR, 0xFFFF);
        assert_eq!(pwm.counter(0), 0xFFFF);
        // Must not overflow; CTR >= TOP forces a turnaround to counting down.
        pwm.step();
        assert_eq!(
            pwm.counter(0),
            0xFFFE,
            "above TOP: counts down, no overflow"
        );
        // And it keeps heading toward 0 without wrapping past 0xFFFF.
        for _ in 0..5 {
            pwm.step();
        }
        assert_eq!(pwm.counter(0), 0xFFF9, "monotonic descent toward 0");
    }

    /// Regression: trailing-edge mode with CTR > TOP must wrap cleanly to 0
    /// rather than counting further up and overflowing.
    #[test]
    fn trailing_edge_ctr_above_top_wraps() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 10);
        pwm.write(CSR, CSR_EN); // trailing-edge (PH_CORRECT=0)
        pwm.write(INTE, 1); // observe the wrap through step()'s return
        pwm.write(CTR, 0xFFFF);
        assert_eq!(pwm.counter(0), 0xFFFF);
        // CTR >= TOP => wrap to 0 (no `ctr += 1` overflow).
        assert!(pwm.step(), "wraps to 0 from above TOP");
        assert_eq!(pwm.counter(0), 0);
    }

    /// DIVMODE=01 (B-pin high gated): counter advances on the divided clock
    /// only while the most recently observed B-pin level is high.
    #[test]
    fn divmode_bhigh_gates_counter() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0xFFFF);
        // EN + DIVMODE=01 (BHigh)
        pwm.write(CSR, CSR_EN | (1 << CSR_DIVMODE_SHIFT));

        // B-pin low: stepping must not advance the counter even with
        // free-running-equivalent divider settings.
        pwm.observe_b_pin(0, false);
        for _ in 0..10 {
            pwm.step();
        }
        assert_eq!(pwm.counter(0), 0, "BHigh + B=low must not advance");

        // B-pin high: each step advances one count.
        pwm.observe_b_pin(0, true);
        for _ in 0..5 {
            pwm.step();
        }
        assert_eq!(pwm.counter(0), 5, "BHigh + B=high advances per tick");

        // Drop B pin low again: counter freezes.
        pwm.observe_b_pin(0, false);
        for _ in 0..10 {
            pwm.step();
        }
        assert_eq!(pwm.counter(0), 5, "BHigh + B=low freezes counter");
    }

    /// DIVMODE=10 (B-pin rising edge): counter advances once on each 0->1
    /// transition; the clock has no effect.
    #[test]
    fn divmode_brising_counts_edges() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0xFFFF);
        pwm.write(CSR, CSR_EN | (2 << CSR_DIVMODE_SHIFT));

        // Stepping with no edges does nothing.
        for _ in 0..100 {
            pwm.step();
        }
        assert_eq!(pwm.counter(0), 0);

        // Initial sample low, then rising edge -> +1.
        pwm.observe_b_pin(0, false);
        pwm.observe_b_pin(0, true);
        assert_eq!(pwm.counter(0), 1, "0->1 advances once");

        // Holding high does NOT keep counting (only edges matter).
        pwm.observe_b_pin(0, true);
        pwm.observe_b_pin(0, true);
        assert_eq!(pwm.counter(0), 1, "same level repeated = no edge");

        // Falling edge is ignored in BRising mode.
        pwm.observe_b_pin(0, false);
        assert_eq!(pwm.counter(0), 1, "1->0 ignored in BRising");

        // Another rising edge -> +1.
        pwm.observe_b_pin(0, true);
        assert_eq!(pwm.counter(0), 2);
    }

    /// DIVMODE=11 (B-pin falling edge): counter advances once on each 1->0
    /// transition; rising edges are ignored.
    #[test]
    fn divmode_bfalling_counts_edges() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0xFFFF);
        pwm.write(CSR, CSR_EN | (3 << CSR_DIVMODE_SHIFT));

        // Establish initial level high, then drop -> +1.
        pwm.observe_b_pin(0, true);
        pwm.observe_b_pin(0, false);
        assert_eq!(pwm.counter(0), 1, "1->0 advances once");

        // Rising edge ignored.
        pwm.observe_b_pin(0, true);
        assert_eq!(pwm.counter(0), 1, "0->1 ignored in BFalling");

        // Another falling edge -> +1.
        pwm.observe_b_pin(0, false);
        assert_eq!(pwm.counter(0), 2);

        // Stepping has no effect on edge-counted modes.
        for _ in 0..50 {
            pwm.step();
        }
        assert_eq!(pwm.counter(0), 2);
    }

    /// Edge counting respects TOP and raises the wrap interrupt.
    #[test]
    fn divmode_brising_wrap_irq() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 2); // wraps after 3 edges (0,1,2 -> wrap to 0)
        pwm.write(INTE, 1);
        pwm.write(CSR, CSR_EN | (2 << CSR_DIVMODE_SHIFT));

        // 3 rising edges -> one wrap.
        for _ in 0..3 {
            pwm.observe_b_pin(0, false);
            pwm.observe_b_pin(0, true);
        }
        assert_eq!(pwm.counter(0), 0, "wrapped");
        assert_eq!(pwm.read(INTR) & 1, 1, "wrap IRQ latched");
    }

    /// needs_stepping is true for FreeRunning and BHigh modes; false for
    /// pure edge-counted modes (they don't consume the divided clock).
    #[test]
    fn needs_stepping_reflects_modes() {
        let mut pwm = Pwm::new();
        assert!(!pwm.needs_stepping(), "nothing enabled");

        pwm.write(CSR, CSR_EN); // FreeRunning
        assert!(pwm.needs_stepping(), "free-running needs stepping");

        pwm.write(CSR, CSR_EN | (1 << CSR_DIVMODE_SHIFT)); // BHigh
        assert!(pwm.needs_stepping(), "BHigh needs stepping (gated clock)");

        pwm.write(CSR, CSR_EN | (2 << CSR_DIVMODE_SHIFT)); // BRising
        assert!(
            !pwm.needs_stepping(),
            "BRising does not consume system clock"
        );
        pwm.write(CSR, CSR_EN | (3 << CSR_DIVMODE_SHIFT)); // BFalling
        assert!(
            !pwm.needs_stepping(),
            "BFalling does not consume system clock"
        );
    }

    /// Disabling a slice via CSR.EN=0 must not advance its counter even when
    /// an observed B-pin transition would have been counted.
    #[test]
    fn disabled_slice_ignores_b_pin_edges() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0xFFFF);
        // BRising configured, but NOT enabled.
        pwm.write(CSR, 2 << CSR_DIVMODE_SHIFT);
        pwm.observe_b_pin(0, false);
        pwm.observe_b_pin(0, true);
        assert_eq!(pwm.counter(0), 0, "disabled slice must not count edges");
    }

    /// observe_b_pin on a free-running slice updates the cached level but
    /// must not perturb the free-running counter cadence.
    #[test]
    fn free_running_ignores_b_pin_input() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0xFFFF);
        pwm.write(CSR, CSR_EN); // FreeRunning
        // Spam B-pin transitions: no effect.
        for _ in 0..20 {
            pwm.observe_b_pin(0, false);
            pwm.observe_b_pin(0, true);
        }
        assert_eq!(pwm.counter(0), 0, "edges must not advance free-running");
        // The free-running clock still works normally.
        pwm.step();
        assert_eq!(pwm.counter(0), 1);
    }

    #[test]
    fn div_zero_is_max_divider() {
        let mut pwm = Pwm::new();
        pwm.write(TOP, 0xFFFF);
        pwm.write(DIV, 0); // INT=0 => divide by 256
        pwm.write(CSR, CSR_EN);
        // 256 sys ticks per edge: 255 ticks produce no edge.
        for _ in 0..255 {
            pwm.step();
        }
        assert_eq!(pwm.counter(0), 0, "no edge within 255 ticks at DIV=256");
        pwm.step();
        assert_eq!(pwm.counter(0), 1, "edge at the 256th tick");
    }
}
