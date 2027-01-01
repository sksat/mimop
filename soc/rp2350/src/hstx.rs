//! RP2350 HSTX — high-speed serial transmit (datasheet §12.11).
//!
//! # Model
//!
//! [`Hstx`] is a self-contained state machine. [`Hstx::step_cycle`] advances
//! exactly **one HSTX clock cycle**; it knows nothing about `clk_sys`. The
//! system calls it as often as `CLK_HSTX_CTRL` and `CLK_HSTX_DIV` ask for in
//! one cycle of clk_sys (`Clocks::hstx_cycles`), and not at all while the
//! clock is off. At more than one cycle per tick the pads show the last one.
//!
//! Per HSTX cycle, in order:
//!
//! 1. **Refill**: if the output shift register is empty it pulls one 32-bit
//!    word — directly from the FIFO (`CSR.EXPAND_EN=0`) or from the command
//!    expander. Refill and first output happen in the same cycle, so a
//!    continuous data supply produces no bubble (§12.11.2).
//! 2. **Shift**: if the shift register holds data, the bit crossbar derives
//!    the P (first half-cycle) and N (second half-cycle) value of each of
//!    the 8 outputs from the *current* register value (`SEL_P` / `SEL_N` /
//!    `INV`, or the clock generator for `CLK=1`), the clock generator
//!    advances by one HSTX cycle, the register is right-rotated by
//!    `CSR.SHIFT`, and the shift count increments. After `N_SHIFTS` (0 means
//!    32) shifts the register is empty.
//! 3. **Expander look-ahead**: if the expander is waiting for a command and
//!    did not pop the FIFO this cycle, it pops (decodes) the next command.
//!    This is what lets `N_SHIFTS > 1` hide the command bubble (§12.11.5).
//!
//! With no data available the register stays empty: nothing shifts, the
//! clock generator does not advance, and the pads **hold** their last
//! values.
//!
//! ## Clock generator (§12.11.4, CSR.CLKDIV/CLKPHASE)
//!
//! A half-cycle counter `h` with period `2 * CLKDIV` (CLKDIV 0 → 16). The
//! generated clock is low while `h < CLKDIV` (first half of the period) and
//! high otherwise. On a shifted cycle P takes the level at `h`, N the level
//! at `h + 1`, and `h` advances by 2. While `CSR.EN` is low the counter is
//! held at `CLKPHASE` (reduced modulo the period — values `>= 2*CLKDIV`
//! are documented as undefined) and the clock outputs show that level.
//!
//! This follows the CSR.CLKPHASE register description, whose worked example
//! (CLKDIV=2, CLKPHASE=1: first rising edge 0.5 cycles, first falling edge
//! 1.5 cycles after the first data) it reproduces. The §12.11.4.1 SDR
//! settings (CLKDIV=1 with CLKPHASE=1 "rising" / CLKPHASE=2 "falling") are
//! not consistent with that description (CLKPHASE=2 is out of range, and
//! CLKPHASE=1 puts the rising edge on the cycle boundary): we pin their
//! waveforms as-is and only guarantee what the datasheet also states, that
//! the two settings are inverses of each other. Concretely, under this
//! model the §12.11.4.1 "active rising edge" setting (CLKDIV=1,
//! CLKPHASE=1) gives P=high, N=low, i.e. a *falling* edge at the data
//! centre; the centre-aligned rising-edge SDR clock is CLKDIV=1,
//! CLKPHASE=0 (P=low, N=high). Firmware that copies the §12.11.4.1 values
//! therefore sees an inverted clock here. Not HIL-verified.
//!
//! ## Command expander (§12.11.5)
//!
//! Explicit state machine [`ExpanderState`]: `NeedCommand` →
//! `NeedInitialData` → `Emitting` → … Commands occupy the low 16 bits of a
//! FIFO word (opcode `[15:12]`, count `[11:0]`, 0 = infinite; the upper 16
//! bits are ignored). The expander pops the FIFO at most once per cycle.
//!
//! * `RAW` (0x0): each data word yields `RAW_N_SHIFTS` (0 → 32) output
//!   words, rotating right by `RAW_SHIFT` after each; then a fresh word is
//!   popped. A count that ends mid data word discards the remainder.
//! * `RAW_REPEAT` (0x1): pops one data word, then recirculates it rotating
//!   by `RAW_SHIFT` per output word (RAW_N_SHIFTS ignored).
//! * `NOP` (0xf): no data.
//! * The count is the number of words delivered to the output shifter.
//! * The cycle that pops a command delivers no word (bubble). A command is
//!   popped either on a refill request (the shifter is empty → a visible
//!   bubble) or ahead of time on a cycle where the shifter is busy for the
//!   whole cycle and so takes nothing from the expander (look-ahead; hides
//!   the bubble when `CSR.N_SHIFTS > 1`). A cycle on which the expander
//!   hands a word to the shifter never also pops a command, whether that
//!   word came from the FIFO or from the expansion register (RAW_REPEAT /
//!   RAW with `RAW_N_SHIFTS > 1`), so with `N_SHIFTS = 1` every command
//!   costs one bubble cycle.
//! * `TMDS` (0x2) and `TMDS_REPEAT` (0x3) do the same with the `ENC_*` fields
//!   and encode three lanes of colour data into each output word
//!   (`EXPAND_TMDS`, [`crate::tmds`]). The datasheet does not say when the DC
//!   balance starts over. Here a RAW command clears it, as DVI 1.0 §3.2.3 asks
//!   for during blanking, and so does `CSR.EN` = 0.
//! * Popping a reserved opcode moves the expander to
//!   [`ExpanderState::Reserved`]: it stops consuming the FIFO and produces
//!   nothing until `CSR.EN` is cleared.
//!
//! ## Coupled mode (§12.11.6)
//!
//! With `CSR.COUPLED_MODE` crossbar indices 24–31 select outputs 12–19 of the
//! PIO in `COUPLED_SEL`. They reach the pads in every cycle while `EN` is set,
//! whether or not the shift register holds data. `COUPLED_SEL` = 3 reads 0.
//!
//! ## Not modelled
//!
//! * Asynchronous-crossing latency of the control registers, and pad output level of data pins before the first
//!   shift / after `EN` drops (they hold the last driven value, initially 0).
//!
//! ## Observation
//!
//! The canonical output is a trace of [`HstxSample`]s, recorded only when
//! enabled via [`Hstx::enable_trace`] (bounded ring). A sample is recorded
//! for every cycle in which the HSTX *made progress* — it shifted, or the
//! expander consumed a FIFO word (`shifted = false`: a bubble). Pure stall
//! cycles record nothing, so the system's idle fast path (skipping
//! `step_cycle` while [`Hstx::is_active`] is false) is observationally
//! equivalent to stepping every cycle.

use std::collections::VecDeque;

use crate::tmds::Lanes;
use mimop::time::Tick;
use mimop_rp_common::write_kind::WriteKind;

/// HSTX_CTRL register block (APB, with the usual atomic aliases).
pub const HSTX_CTRL_BASE: u32 = 0x400C_0000;
/// HSTX_FIFO register block (AHB FASTPERI).
pub const HSTX_FIFO_BASE: u32 = 0x5060_0000;
/// FIFO depth in 32-bit words (§12.11.1).
pub const HSTX_FIFO_DEPTH: usize = 8;
/// System DREQ index (pico-sdk `DREQ_HSTX`).
pub const DREQ_HSTX: u8 = 52;
/// HSTX output bit 0 appears on GPIO12 … bit 7 on GPIO19.
pub const HSTX_FIRST_GPIO: usize = 12;
/// Number of HSTX outputs.
pub const HSTX_PIN_COUNT: usize = 8;
/// IO_BANK0 FUNCSEL value selecting HSTX on GPIO12..19
/// (pico-sdk `GPIO_FUNC_HSTX`).
pub const FUNCSEL_HSTX: u8 = 0;

// Register offsets / masks / reset values (pico-sdk hstx_ctrl.h / hstx_fifo.h).
const CSR: u32 = 0x00;
const BIT0: u32 = 0x04;
const BIT7: u32 = 0x20;
const EXPAND_SHIFT: u32 = 0x24;
const EXPAND_TMDS: u32 = 0x28;
const CSR_MASK: u32 = 0xff1f_1f73;
const CSR_RESET: u32 = 0x1005_0600;
const BIT_MASK: u32 = 0x0003_1f1f;
const EXPAND_SHIFT_MASK: u32 = 0x1f1f_1f1f;
const EXPAND_SHIFT_RESET: u32 = 0x0100_0100;
const EXPAND_TMDS_MASK: u32 = 0x00ff_ffff;

const FIFO_STAT: u32 = 0x0;
const FIFO_FIFO: u32 = 0x4;
const STAT_FULL: u32 = 1 << 8;
const STAT_EMPTY: u32 = 1 << 9;
const STAT_WOF: u32 = 1 << 10;

const CSR_EN: u32 = 1 << 0;
const CSR_EXPAND_EN: u32 = 1 << 1;
const CSR_COUPLED_MODE: u32 = 1 << 4;
const BIT_INV: u32 = 1 << 16;
const BIT_CLK: u32 = 1 << 17;

const OP_RAW: u16 = 0x0;
const OP_RAW_REPEAT: u16 = 0x1;
const OP_TMDS: u16 = 0x2;
const OP_TMDS_REPEAT: u16 = 0x3;
const OP_NOP: u16 = 0xf;

/// One recorded HSTX cycle. Bit `i` of `p` / `n` is output `i` (GPIO
/// `12 + i`) during the first / second half of the cycle. On a bubble
/// (`shifted = false`) `p` / `n` are the held pad values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HstxSample {
    pub tick: Tick,
    pub p: u8,
    pub n: u8,
    pub shifted: bool,
}

/// Internal HSTX datapath state (see [`Hstx::datapath_state`]). `fifo`
/// holds the queued words oldest first; entries at and above `fifo_level`
/// are 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HstxDatapathState {
    pub bit: [u32; HSTX_PIN_COUNT],
    pub expand_shift: u32,
    pub expand_tmds: u32,
    pub fifo: [u32; HSTX_FIFO_DEPTH],
    pub fifo_level: u8,
    pub shreg: u32,
    pub shreg_valid: bool,
    pub shreg_count: u8,
    pub clk_phase: u8,
    pub exp_repeat: bool,
    pub exp_encode: bool,
    pub exp_lanes: Lanes,
    /// `None` = infinite count.
    pub exp_remaining: Option<u16>,
    pub exp_data: u32,
    pub exp_data_valid: bool,
    pub exp_used: u8,
}

/// Command expander state (§12.11.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExpanderState {
    /// Next FIFO word is a command.
    NeedCommand,
    /// A data command was decoded; its first data word has not been popped
    /// yet.
    NeedInitialData,
    /// Delivering words for the current command.
    Emitting,
    /// A reserved opcode was popped; stalled until `CSR.EN` is cleared.
    Reserved,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Expander {
    state: ExpanderState,
    /// Current command is RAW_REPEAT or TMDS_REPEAT.
    repeat: bool,
    /// Current command is TMDS or TMDS_REPEAT.
    encode: bool,
    lanes: Lanes,
    /// Words still to deliver; `None` = infinite (count field 0).
    remaining: Option<u16>,
    /// Expansion shift register contents.
    data: u32,
    /// Expansion shift register holds usable data.
    data_valid: bool,
    /// Outputs already taken from the current data word.
    used: u8,
}

impl Expander {
    fn new() -> Self {
        Self {
            state: ExpanderState::NeedCommand,
            repeat: false,
            encode: false,
            lanes: Lanes::default(),
            remaining: None,
            data: 0,
            data_valid: false,
            used: 0,
        }
    }

    fn decode(&mut self, word: u32) {
        let cmd = word as u16;
        let op = cmd >> 12;
        let count = cmd & 0x0fff;
        self.data_valid = false;
        self.used = 0;
        self.state = match op {
            OP_RAW | OP_RAW_REPEAT | OP_TMDS | OP_TMDS_REPEAT => {
                self.repeat = op & 1 != 0;
                self.encode = op & 2 != 0;
                if !self.encode {
                    self.lanes = Lanes::default();
                }
                self.remaining = (count != 0).then_some(count);
                ExpanderState::NeedInitialData
            }
            OP_NOP => ExpanderState::NeedCommand,
            _ => ExpanderState::Reserved,
        };
    }

    /// Can deliver a word without touching the FIFO.
    fn has_buffered_word(&self) -> bool {
        self.state == ExpanderState::Emitting && self.data_valid
    }
}

/// Bounded sample ring (opt-in).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Trace {
    cap: usize,
    buf: VecDeque<HstxSample>,
}

/// RP2350 HSTX peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Hstx {
    csr: u32,
    bit: [u32; HSTX_PIN_COUNT],
    expand_shift: u32,
    expand_tmds: u32,

    fifo: VecDeque<u32>,
    wof: bool,

    /// Output shift register.
    shreg: u32,
    shreg_valid: bool,
    shreg_count: u8,

    /// Clock generator half-cycle counter.
    clk_phase: u8,

    exp: Expander,

    pad_p: u8,
    pad_n: u8,

    #[serde(skip)]
    trace: Option<Trace>,
}

impl Default for Hstx {
    fn default() -> Self {
        Self::new()
    }
}

impl Hstx {
    /// Validate bounded FIFO and trace geometry from saved state.
    pub fn valid_saved_state(&self) -> bool {
        self.fifo.len() <= HSTX_FIFO_DEPTH
            // CSR may have got a smaller divider or shift count since the last cycle.
            && self.clk_phase < 32
            && self.shreg_count <= 32
            && self.exp.lanes.valid()
    }

    /// Power-on / reset state.
    pub fn new() -> Self {
        let mut h = Self {
            csr: CSR_RESET,
            bit: [0; HSTX_PIN_COUNT],
            expand_shift: EXPAND_SHIFT_RESET,
            expand_tmds: 0,
            fifo: VecDeque::with_capacity(HSTX_FIFO_DEPTH),
            wof: false,
            shreg: 0,
            shreg_valid: false,
            shreg_count: 0,
            clk_phase: 0,
            exp: Expander::new(),
            pad_p: 0,
            pad_n: 0,
            trace: None,
        };
        h.reset_datapath();
        h
    }

    // -- CSR field accessors ------------------------------------------------

    fn en(&self) -> bool {
        self.csr & CSR_EN != 0
    }

    fn expand_en(&self) -> bool {
        self.csr & CSR_EXPAND_EN != 0
    }

    fn shift(&self) -> u32 {
        (self.csr >> 8) & 0x1f
    }

    fn n_shifts(&self) -> u8 {
        match (self.csr >> 16) & 0x1f {
            0 => 32,
            n => n as u8,
        }
    }

    /// Clock period in HSTX cycles (1..=16).
    fn clkdiv(&self) -> u8 {
        match self.csr >> 28 {
            0 => 16,
            d => d as u8,
        }
    }

    fn clkphase(&self) -> u8 {
        ((self.csr >> 24) & 0xf) as u8
    }

    /// `RAW_*` or `ENC_*` half of EXPAND_SHIFT for the current command.
    fn exp_shift(&self) -> u32 {
        self.expand_shift >> if self.exp.encode { 16 } else { 0 }
    }

    // -- MMIO ---------------------------------------------------------------

    /// Read an HSTX_CTRL register (`offset` within the 4 KB block).
    pub fn read_ctrl(&self, offset: u32) -> u32 {
        match offset {
            CSR => self.csr,
            BIT0..=BIT7 if offset.is_multiple_of(4) => self.bit[((offset - BIT0) / 4) as usize],
            EXPAND_SHIFT => self.expand_shift,
            EXPAND_TMDS => self.expand_tmds,
            _ => 0,
        }
    }

    /// Write an HSTX_CTRL register. All fields are plain RW, so the atomic
    /// aliases are a read-modify-write of the stored value.
    pub fn write_ctrl(&mut self, offset: u32, value: u32, kind: WriteKind) {
        let was_en = self.en();
        let v = kind.apply(self.read_ctrl(offset), value);
        match offset {
            CSR => self.csr = v & CSR_MASK,
            BIT0..=BIT7 if offset.is_multiple_of(4) => {
                self.bit[((offset - BIT0) / 4) as usize] = v & BIT_MASK;
            }
            EXPAND_SHIFT => self.expand_shift = v & EXPAND_SHIFT_MASK,
            EXPAND_TMDS => self.expand_tmds = v & EXPAND_TMDS_MASK,
            _ => return,
        }
        // "The shift counter and clock generator are also reset to their
        // initial state for as long as EN is low" — re-apply after every
        // configuration write while disabled so CLKPHASE / BITx changes
        // are reflected on the idle clock outputs. The write that raises EN
        // may also change CLKPHASE/CLKDIV ("safe to modify them in the same
        // register write that sets EN from low to high"), so it too starts
        // from the freshly configured initial state.
        if !was_en || !self.en() {
            self.reset_datapath();
        }
    }

    /// Read an HSTX_FIFO register. `FIFO` is write-only and reads 0 with no
    /// side effect.
    pub fn read_fifo(&self, offset: u32) -> u32 {
        match offset {
            FIFO_STAT => self.stat(),
            _ => 0,
        }
    }

    /// Write an HSTX_FIFO register.
    ///
    /// * `FIFO`: pushes `value` (atomic-alias kind ignored — FIFO data, like
    ///   PIO TXF). Pushing when full discards the word and sets `WOF`.
    /// * `STAT`: `WOF` is write-one-to-clear. A normal or SET-alias write
    ///   with bit 10 set clears it; CLR / XOR alias writes do not (the
    ///   alias semantics on a WC field are not documented — our choice).
    pub fn write_fifo(&mut self, offset: u32, value: u32, kind: WriteKind) {
        match offset {
            FIFO_FIFO => self.push_fifo(value),
            FIFO_STAT
                if matches!(kind, WriteKind::Normal | WriteKind::Set) && value & STAT_WOF != 0 =>
            {
                self.wof = false;
            }
            _ => {}
        }
    }

    fn stat(&self) -> u32 {
        let level = self.fifo.len() as u32;
        let mut s = level;
        if self.fifo_full() {
            s |= STAT_FULL;
        }
        if self.fifo.is_empty() {
            s |= STAT_EMPTY;
        }
        if self.wof {
            s |= STAT_WOF;
        }
        s
    }

    /// Push one word into the FIFO (CPU or DMA write to `FIFO`).
    pub fn push_fifo(&mut self, word: u32) {
        if self.fifo_full() {
            self.wof = true;
        } else {
            self.fifo.push_back(word);
        }
    }

    pub fn fifo_level(&self) -> usize {
        self.fifo.len()
    }

    pub fn fifo_full(&self) -> bool {
        self.fifo.len() >= HSTX_FIFO_DEPTH
    }

    /// DREQ_HSTX: asserted while the FIFO has space. Independent of `EN`
    /// and the expander so DMA can prefill before enabling.
    pub fn dreq(&self) -> bool {
        !self.fifo_full()
    }

    // -- Datapath -----------------------------------------------------------

    /// Hold state for `EN` low: flush the shifter, reset the expander, put
    /// the clock generator at `CLKPHASE` and drive its idle level onto the
    /// clock outputs. Data outputs hold. The FIFO is untouched.
    fn reset_datapath(&mut self) {
        self.shreg = 0;
        self.shreg_valid = false;
        self.shreg_count = 0;
        self.exp = Expander::new();
        let period = 2 * self.clkdiv();
        self.clk_phase = self.clkphase() % period;
        let lvl = self.clk_level(self.clk_phase);
        for i in 0..HSTX_PIN_COUNT {
            let cfg = self.bit[i];
            if cfg & BIT_CLK != 0 {
                let v = lvl ^ (cfg & BIT_INV != 0);
                let m = 1u8 << i;
                self.pad_p = (self.pad_p & !m) | ((v as u8) << i);
                self.pad_n = (self.pad_n & !m) | ((v as u8) << i);
            }
        }
    }

    /// Clock generator level at half-cycle count `h`.
    fn clk_level(&self, h: u8) -> bool {
        h >= self.clkdiv()
    }

    /// True when a call to [`Self::step_cycle`] could make progress. When
    /// false, stepping is a no-op and may be skipped (idle fast path).
    /// Derived purely from state: re-arms automatically on a FIFO push or
    /// on `EN` rising.
    #[inline(always)]
    pub fn is_active(&self) -> bool {
        if !self.en() {
            return false;
        }
        if self.shreg_valid || self.coupled_mask() != 0 {
            return true;
        }
        if self.expand_en() {
            match self.exp.state {
                ExpanderState::Reserved => false,
                _ => !self.fifo.is_empty() || self.exp.has_buffered_word(),
            }
        } else {
            !self.fifo.is_empty()
        }
    }

    /// The PIO behind crossbar indices 24–31, if coupled mode is on.
    pub fn coupled_pio(&self) -> Option<usize> {
        (self.csr & CSR_COUPLED_MODE != 0).then_some((self.csr >> 5) as usize & 3)
    }

    /// Outputs with a crossbar index that selects the PIO.
    fn coupled_mask(&self) -> u8 {
        if self.csr & CSR_COUPLED_MODE == 0 {
            return 0;
        }
        (0..HSTX_PIN_COUNT)
            .filter(|&i| {
                let cfg = self.bit[i];
                cfg & BIT_CLK == 0 && (cfg & 0x18 == 0x18 || cfg & 0x1800 == 0x1800)
            })
            .fold(0, |mask, i| mask | 1 << i)
    }

    /// Advance exactly one HSTX cycle. `tick` only labels trace samples.
    /// `pio` carries outputs 12–19 of the coupled PIO. Returns whether the
    /// cycle made progress (shifted, consumed FIFO or showed PIO outputs).
    pub fn step_cycle(&mut self, tick: Tick, pio: u8) -> bool {
        if !self.en() {
            return false;
        }
        let mut popped = false;
        // Whether the shifter asked for a word this cycle. The expander
        // cannot both deliver a word to the shifter and pop a command in
        // the same cycle (§12.11.5), so look-ahead is only allowed
        // on cycles where the shifter was busy for the whole cycle.
        let refill_cycle = !self.shreg_valid;

        // 1. Refill.
        if refill_cycle {
            let word = if self.expand_en() {
                self.expander_produce(&mut popped)
            } else {
                let w = self.fifo.pop_front();
                popped = w.is_some();
                w
            };
            if let Some(w) = word {
                self.shreg = w;
                self.shreg_valid = true;
                self.shreg_count = 0;
            }
        }

        // 2. Shift.
        let shifted = self.shreg_valid;
        let coupled = self.coupled_mask();
        if shifted {
            self.emit(0xff, pio);
            self.shift_out();
        } else if coupled != 0 {
            self.emit(coupled, pio);
        }

        // 3. Expander command look-ahead: only while the shifter was busy
        //    for the whole cycle (so the expander delivered nothing) and at
        //    most one FIFO pop per cycle.
        if self.expand_en()
            && !refill_cycle
            && !popped
            && self.exp.state == ExpanderState::NeedCommand
            && let Some(cmd) = self.fifo.pop_front()
        {
            popped = true;
            self.exp.decode(cmd);
        }

        let progressed = shifted || popped || coupled != 0;
        if progressed && let Some(tr) = &mut self.trace {
            if tr.buf.len() == tr.cap {
                tr.buf.pop_front();
            }
            tr.buf.push_back(HstxSample {
                tick,
                p: self.pad_p,
                n: self.pad_n,
                shifted,
            });
        }
        progressed
    }

    /// Drive the `pins` from the crossbar and the clock generator.
    fn emit(&mut self, pins: u8, pio: u8) {
        let source = match self.coupled_pio() {
            Some(_) => self.shreg & 0x00ff_ffff | u32::from(pio) << 24,
            None => self.shreg,
        };
        let period = 2 * self.clkdiv();
        let clk_p = self.clk_level(self.clk_phase);
        let clk_n = self.clk_level((self.clk_phase + 1) % period);
        let mut p = 0u8;
        let mut n = 0u8;
        for (i, &cfg) in self.bit.iter().enumerate() {
            let inv = cfg & BIT_INV != 0;
            let (bp, bn) = if cfg & BIT_CLK != 0 {
                (clk_p, clk_n)
            } else {
                let sel_p = cfg & 0x1f;
                let sel_n = (cfg >> 8) & 0x1f;
                ((source >> sel_p) & 1 != 0, (source >> sel_n) & 1 != 0)
            };
            p |= ((bp ^ inv) as u8) << i;
            n |= ((bn ^ inv) as u8) << i;
        }
        self.pad_p = self.pad_p & !pins | p & pins;
        self.pad_n = self.pad_n & !pins | n & pins;
    }

    /// Rotate the shift register, count and advance the clock generator.
    fn shift_out(&mut self) {
        self.clk_phase = (self.clk_phase + 2) % (2 * self.clkdiv());
        self.shreg = self.shreg.rotate_right(self.shift());
        self.shreg_count += 1;
        if self.shreg_count >= self.n_shifts() {
            self.shreg_valid = false;
        }
    }

    /// Ask the expander for the next word for the output shifter.
    fn expander_produce(&mut self, popped: &mut bool) -> Option<u32> {
        match self.exp.state {
            ExpanderState::NeedCommand => {
                let cmd = self.fifo.pop_front()?;
                *popped = true;
                self.exp.decode(cmd);
                None // command pop cycle: no output word (bubble)
            }
            ExpanderState::NeedInitialData | ExpanderState::Emitting => {
                if !self.exp.data_valid {
                    let d = self.fifo.pop_front()?;
                    *popped = true;
                    self.exp.data = d;
                    self.exp.data_valid = true;
                    self.exp.used = 0;
                    self.exp.state = ExpanderState::Emitting;
                }
                Some(self.expander_take_word())
            }
            ExpanderState::Reserved => None,
        }
    }

    fn expander_take_word(&mut self) -> u32 {
        let cfg = self.exp_shift();
        let n_shifts = match (cfg >> 8) & 0x1f {
            0 => 32,
            n => n as u8,
        };
        let tmds = self.expand_tmds;
        let e = &mut self.exp;
        let w = if e.encode {
            (0..3).fold(0, |word, lane| {
                let cfg = tmds >> (8 * lane);
                let aligned = e.data.rotate_right(cfg & 0x1f);
                word | e.lanes.encode(lane, aligned, cfg >> 5) << (10 * lane)
            })
        } else {
            e.data
        };
        e.data = e.data.rotate_right(cfg & 0x1f);
        if !e.repeat {
            e.used += 1;
            if e.used >= n_shifts {
                e.data_valid = false;
            }
        }
        if let Some(r) = &mut e.remaining {
            *r -= 1;
            if *r == 0 {
                e.state = ExpanderState::NeedCommand;
                e.data_valid = false;
            }
        }
        w
    }

    // -- Observation --------------------------------------------------------

    /// Current P (first half-cycle) output byte; bit `i` = GPIO `12 + i`.
    pub fn pad_p(&self) -> u8 {
        self.pad_p
    }

    /// Current N (second half-cycle, i.e. end-of-cycle) output byte.
    pub fn pad_n(&self) -> u8 {
        self.pad_n
    }

    /// Full internal datapath state (configuration, FIFO contents, output
    /// shift register, clock generator, expander registers) for snapshots
    /// and determinism diffs. The trace buffer is not included.
    pub fn datapath_state(&self) -> HstxDatapathState {
        let mut fifo = [0u32; HSTX_FIFO_DEPTH];
        for (dst, &w) in fifo.iter_mut().zip(&self.fifo) {
            *dst = w;
        }
        HstxDatapathState {
            bit: self.bit,
            expand_shift: self.expand_shift,
            expand_tmds: self.expand_tmds,
            fifo,
            fifo_level: self.fifo.len() as u8,
            shreg: self.shreg,
            shreg_valid: self.shreg_valid,
            shreg_count: self.shreg_count,
            clk_phase: self.clk_phase,
            exp_repeat: self.exp.repeat,
            exp_encode: self.exp.encode,
            exp_lanes: self.exp.lanes,
            exp_remaining: self.exp.remaining,
            exp_data: self.exp.data,
            exp_data_valid: self.exp.data_valid,
            exp_used: self.exp.used,
        }
    }

    pub fn expander_state(&self) -> ExpanderState {
        self.exp.state
    }

    /// Enable sample recording into a ring of `capacity` samples (oldest
    /// dropped). Replaces any existing trace.
    pub fn enable_trace(&mut self, capacity: usize) {
        self.trace = Some(Trace {
            cap: capacity.max(1),
            buf: VecDeque::with_capacity(capacity.min(4096)),
        });
    }

    /// Stop recording and drop the buffer.
    pub fn disable_trace(&mut self) {
        self.trace = None;
    }

    /// Drain recorded samples (empty if tracing is disabled).
    pub fn take_trace(&mut self) -> Vec<HstxSample> {
        match &mut self.trace {
            Some(tr) => tr.buf.drain(..).collect(),
            None => Vec::new(),
        }
    }
}

impl mimop::state::RestoreState for Hstx {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState("Hstx state".into()))
        }
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
#[path = "hstx_tests.rs"]
mod tests;
