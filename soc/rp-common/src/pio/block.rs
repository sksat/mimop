/// PIO block: 4 state machines + shared instruction memory + local scheduler.
///
/// Each RP2040 has two PIO blocks (PIO0, PIO1); RP2350 adds a third
/// (PIO2). Each block contains:
/// - 32-entry shared instruction memory
/// - 4 state machines with independent clocking
/// - 8 IRQ flags (shared among SMs)
/// - GPIO output/direction state (committed atomically after batch step)
///
/// The local scheduler batches all SMs due at the same tick and commits
/// GPIO changes atomically after all have executed. This matches hardware
/// behavior where pin changes are visible simultaneously.
///
/// Reference: RP2040 Datasheet §3; RP2350 Datasheet §11.
use mimop::time::Tick;

use super::execute::{ExecResult, GpioPending, PioFifo, SmConfig, SmState, StallReason};
use super::instruction::{Opcode, PioInstruction, SetDestination, SideSetConfig, decode};
use super::irq::IrqPort;
pub use super::version::{PioVersion, V0, V1};

// ---------------------------------------------------------------------------
// Clock divider
// ---------------------------------------------------------------------------

/// 16.8 fixed-point clock divider state per SM.
///
/// RP2040 PIO clkdiv register: `bits[31:16]` = integer part, `bits[15:8]` = fractional part.
/// SM executes one instruction every `ceil(int + frac/256)` system clocks.
/// We use a fractional accumulator to handle sub-cycle timing.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ClkDiv {
    /// Integer part (16 bits). 0 is treated as 65536.
    pub int: u16,
    /// Fractional part (8 bits). 0 means no fractional component.
    pub frac: u8,
    /// Fractional accumulator (0-255). When it overflows 256, adds 1 extra tick.
    accum: u16,
}

impl Default for ClkDiv {
    fn default() -> Self {
        Self {
            int: 1,
            frac: 0,
            accum: 0,
        }
    }
}

impl ClkDiv {
    // Skip whole periods in 16.8 fixed point, retaining the fractional phase.
    fn resume(&mut self, edge: u64, now: u64) -> u64 {
        if edge > now {
            return edge;
        }
        let period = u128::from(if self.int == 0 {
            65536
        } else {
            u32::from(self.int)
        }) * 256
            + u128::from(self.frac);
        let start = u128::from(edge) * 256 + u128::from(self.accum);
        let gap = (u128::from(now) + 1) * 256 - start;
        let next = start + gap.div_ceil(period) * period;
        self.accum = (next & 255) as u16;
        (next >> 8).min(u128::from(u64::MAX)) as u64
    }

    /// Calculate the number of ticks until next execution and update accumulator.
    ///
    /// Returns the period in ticks for this cycle. The fractional accumulator
    /// causes occasional +1 tick periods to maintain average frequency.
    #[inline(always)]
    pub fn period_ticks(&mut self) -> u64 {
        let int_part = if self.int == 0 {
            65536u64
        } else {
            self.int as u64
        };
        if self.frac == 0 {
            return int_part;
        }
        let sum = self.accum + self.frac as u16;
        self.accum = sum & 0xff;
        int_part + (sum >> 8) as u64
    }
}

// ---------------------------------------------------------------------------
// PIO Block
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug))]
struct DecodedCacheEntry {
    key: u32,
    decoded: Option<PioInstruction>,
    fast: FastOp,
}

impl DecodedCacheEntry {
    const EMPTY: Self = Self {
        key: u32::MAX,
        decoded: None,
        fast: FastOp::None,
    };
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug))]
enum FastOp {
    None,
    SetPins(u8),
    SetPindirs(u8),
    SetX(u8),
    SetY(u8),
    Branch,
    PullBlockRetry,
    Out,
}

#[inline]
fn decode_key(raw: u16, side_set: SideSetConfig) -> u32 {
    u32::from(raw) | (u32::from(side_set.count) << 16) | (u32::from(side_set.optional) << 24)
}

fn fast_op(decoded: Option<PioInstruction>) -> FastOp {
    let Some(decoded) = decoded else {
        return FastOp::None;
    };
    if matches!(decoded.opcode, Opcode::Out { .. }) {
        return FastOp::Out;
    }
    if matches!(decoded.opcode, Opcode::Jmp { .. })
        || matches!(
            decoded.opcode,
            Opcode::Mov {
                destination: super::instruction::MovDestination::Y,
                source: super::instruction::MovSource::Y,
                op: super::instruction::MovOp::None
            }
        )
    {
        return FastOp::Branch;
    }
    if decoded.side_set.is_some() {
        return FastOp::None;
    }
    match decoded.opcode {
        Opcode::Set { destination, data } if decoded.delay == 0 => match destination {
            SetDestination::Pins => FastOp::SetPins(data),
            SetDestination::Pindirs => FastOp::SetPindirs(data),
            SetDestination::X => FastOp::SetX(data),
            SetDestination::Y => FastOp::SetY(data),
        },
        Opcode::Pull {
            if_empty: false,
            block: true,
        } => FastOp::PullBlockRetry,
        _ => FastOp::None,
    }
}

pub type PioBlock = PioCore<V0>;
pub type PioBlockV1 = PioCore<V1>;
/// One PIO block with four state machines.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(Debug))]
#[serde(bound = "")]
pub struct PioCore<V: PioVersion> {
    /// Shared instruction memory (32 x 16-bit words).
    pub instr_mem: [u16; 32],

    /// State machine execution state (4 SMs).
    pub sm: [SmState; 4],

    /// State machine configuration (4 SMs).
    pub sm_config: [SmConfig; 4],

    /// Per-SM FIFO.
    pub fifo: [PioFifo; 4],

    /// Per-SM clock divider.
    pub clkdiv: [ClkDiv; 4],

    /// Per-SM next-due tick. Disabled entries use u64::MAX; the enable
    /// bits distinguish them from an enabled SM genuinely due at that tick.
    sm_next_due: [u64; 4],
    // Cache: the minimum is reconstructed from per-SM deadlines.
    #[serde(skip)]
    next_due_cached: u64,
    // Cache: empty entries force every instruction to be decoded from restored memory.
    #[serde(skip, default = "cold_decoded_cache")]
    decoded_cache: [DecodedCacheEntry; 32],
    /// Machines with an execution deadline, including forced retries.
    #[serde(skip)]
    pub(super) active_sm_count: u8,
    #[serde(skip)]
    needs_full_cycle: bool,
    #[serde(skip)]
    pub(super) single_fast: bool,

    /// Shared IRQ flags (8 bits, flags 0-7).
    pub irq_flags: u8,

    /// CTRL register (SM enable bits in [3:0]).
    ctrl: u32,

    /// Block-level GPIO output values (accumulated from all SMs).
    gpio_out: u32,
    /// Block-level GPIO output enable (direction) values.
    gpio_oe: u32,

    /// FDEBUG register: sticky bits for FIFO overflow/underflow.
    /// `bits[27:24]`=TXSTALL, `[19:16]`=TXOVER, `[11:8]`=RXUNDER, `[3:0]`=RXSTALL.
    /// Write-1-to-clear semantics.
    pub fdebug: u32,

    /// INPUT_SYNC_BYPASS register.
    pub input_sync_bypass: u32,

    /// Interrupt enable registers (one per IRQ output: IRQ0, IRQ1).
    pub irq_inte: [u32; 2],
    /// Interrupt force registers (one per IRQ output).
    pub irq_intf: [u32; 2],
    /// Cached: true when any irq_inte or irq_intf is non-zero.
    // Cache: the interrupt enable/force registers are saved.
    #[serde(skip)]
    irq_any_enabled: bool,

    /// Last GPIO input state seen by this PIO block.
    /// Updated on each `step()` call. Used by forced execution (SM_INSTR writes)
    /// so that WAIT/JMP PIN/IN PINS see the most recent GPIO state.
    pub(super) last_gpio_in: u32,

    /// Raw PINCTRL.SIDESET_COUNT per SM (total bits including optional flag).
    /// Stored separately from SmConfig.side_set to allow correct recomputation
    /// when EXECCTRL.SIDE_EN changes.
    pub sideset_count_hw: [u8; 4],

    /// Hardware SIDE_EN bit per SM from EXECCTRL (may differ from
    /// SmConfig.side_set.optional when SIDESET_COUNT=0).
    pub side_en_hw: [bool; 4],

    /// Version-specific state occupies zero postcard bytes on RP2040.
    pub(super) ext: V::Ext,
    #[serde(skip)]
    pub(super) cycle: V::Cycle,
}

fn cold_decoded_cache() -> [DecodedCacheEntry; 32] {
    [DecodedCacheEntry::EMPTY; 32]
}

impl<V: PioVersion> Default for PioCore<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V: PioVersion> PioCore<V> {
    pub fn defer(&mut self, ticks: u64) {
        if let Some(ext) = V::extension_mut(&mut self.ext) {
            for edge in &mut ext.parked_edge {
                if *edge != 0 {
                    *edge = edge.saturating_add(ticks);
                }
            }
        }
        for d in &mut self.sm_next_due {
            *d = d.saturating_add(ticks);
        }
        self.next_due_cached = self.next_due_cached.saturating_add(ticks);
    }
    /// Rebuild all scheduler and decode caches after loading architectural state.
    pub fn restore_caches(&mut self) {
        self.decoded_cache = cold_decoded_cache();
        for fifo in &mut self.fifo {
            fifo.restore_caches();
        }
        for i in 0..4 {
            self.sm[i].enabled = self.sm_enabled(i);
        }
        self.refresh_scheduler();
        self.refresh_next_due();
        self.refresh_irq_cache();
    }

    /// Validate FIFO geometry before the execution engine can index it.
    pub fn valid_saved_state(&self) -> bool {
        (if let Some(e) = V::extension(&self.ext) {
            matches!(e.gpiobase, 0 | 16)
                && (0..4).all(|i| {
                    e.sm[i].valid(&self.fifo[i])
                        && self.sm_config[i].status_n < 32
                        && match self.sm[i].stall {
                            Some(
                                StallReason::IrqWait(n)
                                | StallReason::ExecIrqWait { irq_num: n, .. },
                            ) => n < 24,
                            _ => true,
                        }
                })
        } else {
            self.fifo.iter().all(PioFifo::valid_saved_state)
        }) && self.sm.iter().all(|sm| sm.pc < 32)
            && self.sm_config.iter().all(|config| {
                config.wrap_top < 32
                    && config.wrap_bottom < 32
                    && config.side_set.count <= 5
                    && config.side_set.count + u8::from(config.side_set.optional) <= 5
                    && config.set_count <= 5
                    && config.out_count <= 32
                    && config.push_threshold <= 32
                    && config.pull_threshold <= 32
            })
    }

    pub fn new() -> Self {
        Self {
            instr_mem: [0; 32],
            sm: Default::default(),
            sm_config: std::array::from_fn(|_| SmConfig {
                set_count: if V::Port::V1 { 5 } else { 1 },
                ..Default::default()
            }),
            fifo: Default::default(),
            clkdiv: Default::default(),
            sm_next_due: [u64::MAX; 4],
            next_due_cached: u64::MAX,
            decoded_cache: [DecodedCacheEntry::EMPTY; 32],
            active_sm_count: 0,
            needs_full_cycle: false,
            single_fast: false,
            irq_flags: 0,
            ctrl: 0,
            gpio_out: 0,
            gpio_oe: 0,
            fdebug: 0,
            input_sync_bypass: 0,
            irq_inte: [0; 2],
            irq_intf: [0; 2],
            irq_any_enabled: false,
            last_gpio_in: 0,
            sideset_count_hw: [0; 4],
            side_en_hw: [false; 4],
            ext: Default::default(),
            cycle: Default::default(),
        }
    }

    /// Get the block's GPIO output values (for GPIO merge in system).
    pub fn gpio_out(&self) -> u32 {
        self.gpio_out
    }

    /// Get the block's GPIO output enable values (for GPIO merge in system).
    pub fn gpio_oe(&self) -> u32 {
        self.gpio_oe
    }

    /// Get the last GPIO input state seen by this PIO block.
    /// Used by register interface for forced execution (SM_INSTR writes).
    pub fn last_gpio_in(&self) -> u32 {
        self.last_gpio_in
    }

    /// DMA request order within a block is TX0..TX3 followed by RX0..RX3.
    pub fn dreq_mask(&self) -> u8 {
        let mut mask = 0;
        for (i, fifo) in self.fifo.iter().enumerate() {
            mask |= u8::from(!fifo.tx_full()) << i;
            mask |= u8::from(!fifo.rx_empty()) << (4 + i);
        }
        mask
    }

    /// Returns true if any PIO interrupt enable or force bits are set.
    /// When false, INTS registers are guaranteed to be 0, so the system
    /// can skip PIO IRQ settling entirely — avoiding expensive FIFO checks.
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.irq_any_enabled
    }

    /// Recompute the irq_any_enabled cache. Call after irq_inte/irq_intf writes.
    #[inline]
    pub fn refresh_irq_cache(&mut self) {
        self.irq_any_enabled =
            (self.irq_inte[0] | self.irq_inte[1] | self.irq_intf[0] | self.irq_intf[1]) != 0;
    }

    /// Check if a specific SM is enabled.
    pub fn sm_enabled(&self, sm_index: usize) -> bool {
        self.ctrl & (1 << sm_index) != 0
    }

    /// Enable/disable state machines via CTRL register `bits[3:0]`.
    ///
    /// On RP2040, SM_ENABLE only starts/stops execution. It does NOT reset
    /// SM state (PC, stall, shift registers, FIFO). Use `sm_restart()` for
    /// that (corresponds to CTRL `bits[7:4]` SM_RESTART).
    pub fn set_ctrl(&mut self, value: u32, current_tick: Tick) {
        for i in 0..4 {
            self.resume_program(i, current_tick);
        }
        let old_enable = self.ctrl & 0xF;
        let new_enable = value & 0xF;

        // Handle SM_RESTART bits[7:4] (self-clearing)
        let restart_bits = (value >> 4) & 0xF;
        for i in 0..4 {
            if restart_bits & (1 << i) != 0 {
                self.sm_restart(i);
            }
        }

        // Handle CLKDIV_RESTART bits[11:8] (self-clearing)
        // Resets the fractional accumulator AND re-phases sm_next_due for
        // enabled SMs. This is used to synchronize multiple SMs' clocks.
        let clkdiv_restart_bits = (value >> 8) & 0xF;
        for i in 0..4 {
            if clkdiv_restart_bits & (1 << i) != 0 {
                self.clkdiv[i].accum = 0;
                if let Some(ext) = V::extension_mut(&mut self.ext) {
                    ext.parked_edge[i] = 0;
                    if new_enable & (1 << i) == 0 {
                        ext.parked_edge[i] =
                            current_tick.0.saturating_add(self.clkdiv[i].period_ticks());
                        continue;
                    }
                }
                if old_enable & (1 << i) != 0 {
                    let period = self.clkdiv[i].period_ticks();
                    self.sm_next_due[i] = (current_tick + mimop::time::TickDelta(period)).0;
                }
            }
        }

        // Store only the non-self-clearing bits (enable)
        self.ctrl = (self.ctrl & !0xF) | new_enable;

        for i in 0..4 {
            let was_enabled = old_enable & (1 << i) != 0;
            let is_enabled = new_enable & (1 << i) != 0;

            if is_enabled && !was_enabled {
                // SM just enabled: schedule first execution
                self.sm[i].enabled = true;
                let edge = V::extension_mut(&mut self.ext)
                    .map_or(0, |e| std::mem::take(&mut e.parked_edge[i]));
                self.sm_next_due[i] = if edge == 0 {
                    current_tick.0.saturating_add(self.clkdiv[i].period_ticks())
                } else {
                    self.clkdiv[i].resume(edge, current_tick.0)
                };
            } else if !is_enabled && was_enabled {
                // SM just disabled: stop scheduling but preserve state
                if let Some(ext) = V::extension_mut(&mut self.ext)
                    && clkdiv_restart_bits & (1 << i) == 0
                {
                    ext.parked_edge[i] = self.sm_next_due[i];
                }
                self.sm[i].enabled = false;
                self.sm_next_due[i] = u64::MAX;
            }
            self.schedule_forced(i, current_tick);
        }
        self.refresh_scheduler();
        self.refresh_next_due();
    }

    // §11.5.7. While INSTR owns the execution latch the divider keeps running.
    pub(super) fn resume_program(&mut self, i: usize, now: Tick) {
        if let Some(e) = V::extension_mut(&mut self.ext)
            && e.forced[i]
        {
            self.sm_next_due[i] = if self.sm[i].enabled {
                self.clkdiv[i].resume(std::mem::take(&mut e.parked_edge[i]), now.0)
            } else {
                u64::MAX
            };
        }
    }

    pub(super) fn schedule_forced(&mut self, i: usize, now: Tick) {
        if let Some(e) = V::extension_mut(&mut self.ext)
            && e.forced[i]
        {
            if self.sm[i].enabled {
                e.parked_edge[i] = self.sm_next_due[i];
            }
            self.sm_next_due[i] = now.0.saturating_add(1);
        }
    }

    /// Restart a state machine (CTRL SM_RESTART).
    ///
    /// Per RP2040 datasheet §3.5.6: resets clock divider fractional counter,
    /// stall status, pending delay, ISR/OSR shift counters.
    /// Does NOT reset: PC, X, Y, ISR/OSR data, FIFOs, enabled status.
    pub fn sm_restart(&mut self, sm_idx: usize) {
        if let Some(ext) = V::extension_mut(&mut self.ext) {
            ext.forced[sm_idx] = false;
        }
        self.sm[sm_idx].release_pins();
        self.sm[sm_idx].stall = None;
        self.sm[sm_idx].delay_remaining = 0;
        self.sm[sm_idx].isr = 0;
        self.sm[sm_idx].isr_shift_count = 0;
        self.sm[sm_idx].osr_shift_count = 32;
        self.sm[sm_idx].osr_loaded = false;
        // PC, X, Y, OSR data, FIFOs are all preserved.
    }

    /// Read the CTRL register.
    pub fn ctrl(&self) -> u32 {
        self.ctrl
    }

    /// Compact, read-only snapshot of one state machine.
    ///
    /// Captures the register-visible view of `SMx` that a debugger or the
    /// system-level `SnapshotRecorder` needs without exposing the
    /// inner [`super::execute::SmState`] / [`super::execute::SmConfig`]
    /// fields beyond what `read_reg` already returns.
    ///
    /// `clkdiv`/`execctrl`/`shiftctrl`/`pinctrl` are taken via the public
    /// register-read path so the encoding matches what firmware would
    /// observe at the MMIO offsets — keeping the snapshot identical to
    /// what a probe-rs reader would see.
    pub fn sm_snapshot(&self, sm_idx: usize) -> PioSmSnapshot {
        // Per-SM register offsets come from the single source of truth in
        // `registers.rs` (pub(crate) constants) so a future relocation
        // there cannot silently diverge from the snapshot view.
        use super::registers::{
            SM_CLKDIV, SM_EXECCTRL, SM_PINCTRL, SM_SHIFTCTRL, SM_STRIDE, SM0_BASE,
        };
        let base = SM0_BASE + (sm_idx as u32) * SM_STRIDE;
        PioSmSnapshot {
            pc: self.sm[sm_idx].pc,
            clkdiv: self.read_reg(base + SM_CLKDIV),
            execctrl: self.read_reg(base + SM_EXECCTRL),
            shiftctrl: self.read_reg(base + SM_SHIFTCTRL),
            pinctrl: self.read_reg(base + SM_PINCTRL),
            enabled: self.sm_enabled(sm_idx),
            tx_level: self.fifo[sm_idx].tx_level() as u8,
            rx_level: self.fifo[sm_idx].rx_level() as u8,
        }
    }

    /// Next due tick for this PIO block (earliest across all enabled SMs).
    pub fn next_due(&self) -> Option<Tick> {
        (self.active_sm_count != 0).then_some(Tick(self.next_due_cached))
    }

    /// Scheduler deadline, with MAX for an idle block. Disabled SM entries
    /// are MAX, so the cached minimum already has this representation.
    #[inline]
    pub fn next_due_or_max(&self) -> u64 {
        self.next_due_cached
    }

    /// RP2040 §3.2, §3.5.4. With no PIO writes, a retry can only
    /// reassert TXSTALL and side-set. Stop before any other SM runs,
    /// including a tie where pin priority could change the result.
    pub fn next_before_pio_write(&self) -> u64 {
        if self.needs_full_cycle {
            return self.next_due_cached;
        }
        let due = self.next_due_cached;
        let i = self.sm_next_due.iter().position(|&t| t == due).unwrap();
        let sm = &self.sm[i];
        let cfg = &self.sm_config[i];
        let pc = usize::from(sm.pc & 31);
        let raw = self.instr_mem[pc];
        // §3.4.2. JMP to self without a condition, delay or side-set.
        let idle_jump = sm.stall.is_none()
            && sm.delay_remaining == 0
            && cfg.side_set.count == 0
            && raw == u16::from(sm.pc);
        if !idle_jump && !self.stable_tx_retry(i, pc, raw) {
            return due;
        }
        let mut others = self.sm_next_due;
        others[i] = u64::MAX;
        others.into_iter().min().unwrap()
    }

    fn stable_tx_retry(&self, i: usize, pc: usize, raw: u16) -> bool {
        let sm = &self.sm[i];
        let cfg = &self.sm_config[i];
        if sm.stall != Some(StallReason::PullEmpty)
            || sm.delay_remaining != 0
            || self.fdebug & (1 << (24 + i)) == 0
            || !self.fifo[i].tx_empty()
        {
            return false;
        }
        let entry = self.decoded_cache[pc];
        if entry.key != decode_key(raw, cfg.side_set) {
            return false;
        }
        match entry.fast {
            FastOp::PullBlockRetry => !cfg.autopull,
            FastOp::Out if cfg.autopull && sm.osr_shift_count >= cfg.effective_pull_threshold() => {
                let Some(value) = entry.decoded.and_then(|d| d.side_set) else {
                    return true;
                };
                let pins = if cfg.side_set_pindirs {
                    self.gpio_oe
                } else {
                    self.gpio_out
                };
                let mask = super::execute::pin_mask(cfg.sideset_base, cfg.side_set.count);
                (pins ^ u32::from(value).rotate_left(cfg.sideset_base.into())) & mask == 0
            }
            _ => false,
        }
    }

    /// Advance one unchanged SM strictly before next_before_pio_write()
    /// or an earlier window exit, with constant pin levels.
    pub fn advance_idle_clock(&mut self, end: Tick, pins: u32) -> u64 {
        let i = self.sm_next_due.iter().position(|&t| t < end.0).unwrap();
        debug_assert!(end.0 <= self.next_before_pio_write());
        self.last_gpio_in = pins;
        let div = &mut self.clkdiv[i];
        let due = self.sm_next_due[i];
        // §3.5.2. Find the first enable at or after end in 16.8 units.
        let int = if div.int == 0 {
            65536
        } else {
            u64::from(div.int)
        };
        let period = (int << 8) + u64::from(div.frac);
        let mut left = end.0 - due;
        let mut cycles = 0;
        let mut next = due;
        while left != 0 {
            let span = left.min(1 << 54);
            let phase = u64::from(div.accum);
            let n = ((span << 8) - phase).div_ceil(period);
            let elapsed = n * period + phase;
            div.accum = (elapsed & 255) as u16;
            cycles += n;
            next = next.checked_add(elapsed >> 8).expect("Tick overflow");
            left = end.0.saturating_sub(next);
        }
        self.sm_next_due[i] = next;
        self.refresh_next_due();
        cycles
    }

    #[inline(always)]
    fn can_refill(&self, i: usize) -> bool {
        V::Port::V1
            && self.sm_config[i].autopull
            && self.sm[i].osr_shift_count >= self.sm_config[i].effective_pull_threshold()
            && !self.fifo[i].tx_empty()
    }

    /// A single instruction attempt at the scheduler deadline prevents
    /// crossing it, even if another SM due there is in a delay cycle.
    pub fn next_is_instruction_at(&self, due: u64) -> bool {
        self.next_due_cached == due
            && due != u64::MAX
            && (0..4).any(|i| {
                self.sm_next_due[i] == due
                    && (self.sm[i].delay_remaining == 0
                        || self.sm[i].stall.is_some()
                        || self.can_refill(i))
            })
    }

    /// Earliest instruction attempt (including stall retries), or MAX if idle.
    pub fn next_non_delay_or_max(&self) -> u64 {
        if self.needs_full_cycle {
            return self.next_due_cached;
        }
        let mut next = u64::MAX;
        let mut enabled = self.ctrl & 0xf;
        while enabled != 0 {
            let i = enabled.trailing_zeros() as usize;
            enabled &= enabled - 1;
            let sm = &self.sm[i];
            let due = self.sm_next_due[i];
            if sm.delay_remaining == 0 || sm.stall.is_some() || self.can_refill(i) {
                next = next.min(due);
                continue;
            }
            // The accumulator already includes the period ending at due.
            // Each carry over the remaining periods contributes one tick.
            let div = &self.clkdiv[i];
            let d = u64::from(sm.delay_remaining);
            let int = if div.int == 0 {
                65536
            } else {
                u64::from(div.int)
            };
            let carries = (u64::from(div.accum) + d * u64::from(div.frac)) >> 8;
            next = next.min(due.saturating_add(d * int + carries));
        }
        next
    }

    /// Requires constant pins and an exclusive bound at or before
    /// `next_non_delay_or_max`. Delay cycles have an empty GPIO commit.
    #[cfg(test)]
    fn catch_up_delays_before(&mut self, end: Tick, pins: u32) {
        while self.next_due_cached < end.0 {
            let due = self.next_due_cached;
            self.last_gpio_in = pins;
            for i in 0..4 {
                if self.sm_next_due[i] == due {
                    debug_assert!(self.sm[i].delay_remaining > 0 && self.sm[i].stall.is_none());
                    self.sm[i].delay_remaining -= 1;
                    self.schedule_next(i);
                }
            }
        }
    }

    #[inline]
    pub fn is_due(&self, tick: Tick) -> bool {
        self.active_sm_count != 0 && self.next_due_cached == tick.0
    }

    pub(super) fn refresh_next_due(&mut self) {
        self.next_due_cached = self.sm_next_due[0]
            .min(self.sm_next_due[1])
            .min(self.sm_next_due[2])
            .min(self.sm_next_due[3]);
    }

    #[inline]
    fn decode_at(
        &mut self,
        pc: usize,
        raw: u16,
        side_set: SideSetConfig,
    ) -> Option<PioInstruction> {
        let slot = &mut self.decoded_cache[pc];
        let key = decode_key(raw, side_set);
        if slot.key == key {
            return slot.decoded;
        }
        let decoded = if V::Port::V1 {
            super::instruction::decode_v1(raw, side_set)
        } else {
            decode(raw, side_set)
        };
        *slot = DecodedCacheEntry {
            key,
            decoded,
            fast: fast_op(decoded),
        };
        decoded
    }

    /// Step all SMs that are due at `tick`.
    ///
    /// SMs are processed in order (SM0-SM3). GPIO changes are accumulated
    /// in a `GpioPending` and committed atomically after all SMs execute.
    /// This matches hardware behavior where pin changes from all SMs
    /// become visible simultaneously.
    ///
    /// `gpio_in`: current resolved GPIO input state for this tick.
    #[inline]
    pub fn step(&mut self, tick: Tick, gpio_in: u32) {
        debug_assert_eq!(self.cycle, V::Cycle::default());
        if self.single_fast {
            let i = (self.ctrl & 0xf).trailing_zeros() as usize;
            if self.sm_next_due[i] == tick.0 {
                if !self.step_single_fast(i, gpio_in) {
                    self.step_sole(i, gpio_in);
                }
                return;
            }
        }
        self.step_general(tick, gpio_in);
    }

    // The slow paths of `step` are tail calls, so its fast path saves no registers for them.
    #[inline(never)]
    fn step_sole(&mut self, i: usize, gpio_in: u32) {
        let effects = self.run_sole(i, gpio_in);
        V::commit(&mut self.irq_flags, effects);
    }

    #[inline(never)]
    fn step_general(&mut self, tick: Tick, gpio_in: u32) {
        let effects = self.step_several(tick, gpio_in);
        V::commit(&mut self.irq_flags, effects);
    }

    /// Step a block with several enabled machines. Their clocks usually
    /// differ, so most ticks have one due machine and no pin merge.
    #[inline]
    pub(super) fn step_several(&mut self, tick: Tick, gpio_in: u32) -> V::IrqOut {
        let due = self.due_mask(tick);
        if self.needs_full_cycle || !due.is_power_of_two() {
            return self.run_cycle(tick, gpio_in);
        }
        let i = due.trailing_zeros() as usize;
        if self.try_fast_op(i) {
            self.last_gpio_in = gpio_in;
            self.schedule_next(i);
            return V::effects(std::mem::take(&mut self.cycle));
        }
        self.run_sole(i, gpio_in)
    }

    #[inline(always)]
    fn due_mask(&self, tick: Tick) -> u32 {
        let due = tick.0;
        let mask = ((self.sm_next_due[0] == due) as u32)
            | (((self.sm_next_due[1] == due) as u32) << 1)
            | (((self.sm_next_due[2] == due) as u32) << 2)
            | (((self.sm_next_due[3] == due) as u32) << 3);
        if due == u64::MAX {
            mask & self.ctrl
        } else {
            mask
        }
    }

    /// Run one enabled SM through the inclusive deadline, stopping before
    /// the first unsupported cycle. Returns the number of distinct due ticks.
    /// Other pad sources must be constant and no observer may sample mid-run.
    pub fn run_fast_until(&mut self, end: Tick, pins_of: impl FnOnce(u32, u32) -> u32) -> u64 {
        if !self.single_fast {
            return 0;
        }
        let i = (self.ctrl & 0xf).trailing_zeros() as usize;
        let mut due = Tick(self.sm_next_due[i]);
        let sm = &mut self.sm[i];
        if due > end
            || sm.delay_remaining != 0
            || (V::Port::V1 && self.sm_config[i].autopull && !self.fifo[i].tx_empty())
        {
            return 0;
        }

        // Only SET advances the PC, so the reachable prefix and its loop
        // can be resolved once. The initial PC may lie outside the wrap range.
        #[derive(Clone, Copy)]
        enum Op {
            Stop,
            Pins(u32),
            Pindirs(u32),
            X(u32),
            Y(u32),
            Retry,
        }
        let cfg = &self.sm_config[i];
        let mask = super::execute::pin_mask(cfg.set_base, cfg.set_count);
        let pins = |data: u8| (data as u32).rotate_left(cfg.set_base as u32) & mask;
        let mut ops = [(Op::Stop, 0); 32];
        let mut pc = sm.pc;
        let mut length = 0u64;
        loop {
            let index = (pc & 31) as usize;
            let entry = self.decoded_cache[index];
            if !matches!(ops[index].0, Op::Stop)
                || entry.key != decode_key(self.instr_mem[index], cfg.side_set)
            {
                break;
            }
            // Neither operation changes stall state or FIFO contents.
            let op = match (entry.fast, &sm.stall) {
                (FastOp::SetPins(data), None) => Op::Pins(pins(data)),
                (FastOp::SetPindirs(data), None) => Op::Pindirs(pins(data)),
                (FastOp::SetX(data), None) => Op::X(data as u32),
                (FastOp::SetY(data), None) => Op::Y(data as u32),
                (FastOp::PullBlockRetry, Some(StallReason::PullEmpty))
                    if !cfg.autopull && self.fifo[i].tx_empty() =>
                {
                    Op::Retry
                }
                _ => break,
            };
            pc = if matches!(op, Op::Retry) {
                pc
            } else if pc == cfg.wrap_top {
                cfg.wrap_bottom
            } else {
                (pc + 1) & 31
            };
            ops[index] = (op, pc);
            length += 1;
        }

        let mut cycles = 0;
        // A complete loop of constant assignments is idempotent. Leave one
        // iteration for the final pre-commit sample and any partial suffix.
        if pc == sm.pc && length != 0 && self.clkdiv[i].frac == 0 {
            let period = self.clkdiv[i].period_ticks();
            let available = (end.0 - due.0) / period;
            if available >= length * 2 {
                cycles = (available / length - 1) * length;
                due.0 += cycles * period;
            }
        }
        let mut sampled = (0, 0);
        let mut apply = || {
            let before = (self.gpio_out, self.gpio_oe);
            let (op, next) = ops[(sm.pc & 31) as usize];
            match op {
                Op::Stop => return false,
                Op::Pins(value) => self.gpio_out = (self.gpio_out & !mask) | value,
                Op::Pindirs(value) => self.gpio_oe = (self.gpio_oe & !mask) | value,
                Op::X(value) => sm.x = value,
                Op::Y(value) => sm.y = value,
                Op::Retry => self.fdebug |= 1 << (24 + i),
            }
            sm.pc = next;
            // Neither SET nor an empty PULL retry consumes input. Only the
            // final pre-commit sample is observable, via last_gpio_in.
            sampled = before;
            cycles += 1;
            true
        };
        let div = &mut self.clkdiv[i];
        if div.frac == 0 {
            let period = mimop::time::TickDelta(div.period_ticks());
            while due <= end && apply() {
                due += period;
            }
        } else {
            while due <= end && apply() {
                due += mimop::time::TickDelta(div.period_ticks());
            }
        }
        if cycles != 0 {
            self.last_gpio_in = pins_of(sampled.0, sampled.1);
            self.sm_next_due[i] = due.0;
            self.next_due_cached = due.0;
        }
        cycles
    }

    #[inline(always)]
    pub(super) fn step_single_fast(&mut self, i: usize, gpio_in: u32) -> bool {
        if !self.try_fast_op(i) {
            return false;
        }
        self.last_gpio_in = gpio_in;
        // A single enabled SM is the cached minimum. An integer divider
        // leaves its fractional accumulator untouched.
        let div = &mut self.clkdiv[i];
        let period = if div.frac == 0 {
            if div.int == 0 { 65536 } else { div.int as u64 }
        } else {
            div.period_ticks()
        };
        let next = (Tick(self.sm_next_due[i]) + mimop::time::TickDelta(period)).0;
        self.sm_next_due[i] = next;
        self.next_due_cached = next;
        true
    }

    #[inline(always)]
    fn try_fast_op(&mut self, i: usize) -> bool {
        if self.can_refill(i) {
            return false;
        }
        let sm = &mut self.sm[i];
        if sm.delay_remaining != 0 {
            sm.delay_remaining -= 1;
            return true;
        }
        let pc = (sm.pc as usize) & 0x1f;
        let raw = self.instr_mem[pc];
        let entry = self.decoded_cache[pc];
        if entry.key != decode_key(raw, self.sm_config[i].side_set) {
            return false;
        }
        match entry.fast {
            FastOp::SetPins(data) | FastOp::SetPindirs(data) if sm.stall.is_none() => {
                let config = &self.sm_config[i];
                let mask = super::execute::pin_mask(config.set_base, config.set_count);
                // The SET immediate has at most five bits. Reuse the pin
                // mask instead of building its low-bit form a second time.
                let value = (data as u32).rotate_left(config.set_base as u32) & mask;
                if matches!(entry.fast, FastOp::SetPins(_)) {
                    self.gpio_out = (self.gpio_out & !mask) | (value & mask);
                } else {
                    self.gpio_oe = (self.gpio_oe & !mask) | (value & mask);
                }
                super::execute::advance_pc(&mut self.sm[i], config);
            }
            FastOp::SetX(data) if sm.stall.is_none() => {
                self.sm[i].x = data as u32;
                super::execute::advance_pc(&mut self.sm[i], &self.sm_config[i]);
            }
            FastOp::SetY(data) if sm.stall.is_none() => {
                self.sm[i].y = data as u32;
                super::execute::advance_pc(&mut self.sm[i], &self.sm_config[i]);
            }
            FastOp::PullBlockRetry
                if sm.stall == Some(StallReason::PullEmpty)
                    && !self.sm_config[i].autopull
                    && self.fifo[i].tx_empty() =>
            {
                self.fdebug |= 1 << (24 + i);
            }
            FastOp::Branch if sm.stall.is_none() => {
                return self.cached_branch(i, entry.decoded.unwrap());
            }
            FastOp::Out => return self.cached_out(i, entry.decoded),
            _ => return false,
        }
        true
    }

    #[inline(never)]
    fn cached_branch(&mut self, i: usize, d: PioInstruction) -> bool {
        let sm = &mut self.sm[i];
        let cfg = &self.sm_config[i];
        if let Opcode::Jmp { condition, address } = d.opcode {
            if condition == super::instruction::JmpCondition::Pin {
                return false;
            }
            super::execute::exec_jmp(sm, cfg, condition, address, 0);
        } else {
            super::execute::advance_pc(sm, cfg);
        }
        sm.delay_remaining = d.delay;
        self.cached_side(i, d.side_set);
        true
    }

    // §3.4.5. A single OUT needs no IRQ port. Leave any FIFO
    // transition to the general path so linked V1 blocks see DREQ.
    #[inline(never)]
    fn shift_out(&mut self, i: usize, instr: PioInstruction) -> bool {
        let sm = &mut self.sm[i];
        let cfg = &self.sm_config[i];
        if sm.stall.is_some()
            || (cfg.autopull && sm.osr_shift_count >= cfg.effective_pull_threshold())
        {
            return false;
        }
        let Opcode::Out {
            destination,
            bit_count,
        } = instr.opcode
        else {
            unreachable!()
        };
        if V::Port::V1
            && cfg.autopull
            && sm.osr_shift_count + bit_count >= cfg.effective_pull_threshold()
            && !self.fifo[i].tx_empty()
        {
            return false;
        }
        let mut pending = GpioPending::new();
        super::execute::shift_out(sm, cfg, &mut pending, destination, bit_count);
        super::execute::apply_side_set(cfg, &instr, &mut pending);
        if !V::Port::V1 || sm.stall.is_none() {
            sm.delay_remaining = instr.delay;
        }
        self.commit_gpio(&pending);
        true
    }

    #[inline(never)]
    fn cached_out(&mut self, i: usize, decoded: Option<PioInstruction>) -> bool {
        let (sm, config) = (&self.sm[i], &self.sm_config[i]);
        if sm.stall != Some(StallReason::PullEmpty) {
            return self.shift_out(i, decoded.unwrap());
        }
        if !config.autopull
            || sm.osr_shift_count < config.effective_pull_threshold()
            || !self.fifo[i].tx_empty()
        {
            return false;
        }
        self.fdebug |= 1 << (24 + i);
        self.cached_side(i, decoded.and_then(|d| d.side_set));
        true
    }

    fn cached_side(&mut self, i: usize, side: Option<u8>) {
        let config = &self.sm_config[i];
        if let Some(value) = side {
            let mask = super::execute::pin_mask(config.sideset_base, config.side_set.count);
            let value = u32::from(value).rotate_left(config.sideset_base.into()) & mask;
            let pins = if config.side_set_pindirs {
                &mut self.gpio_oe
            } else {
                &mut self.gpio_out
            };
            *pins = (*pins & !mask) | value;
        }
    }

    /// Step the only due machine.
    #[inline(always)]
    pub(super) fn run_sole(&mut self, i: usize, gpio_in: u32) -> V::IrqOut {
        self.last_gpio_in = gpio_in;
        let mut pending = GpioPending::new();
        self.step_sm(i, &mut pending, gpio_in);
        self.commit_forced(i, &pending);
        V::effects(std::mem::take(&mut self.cycle))
    }

    /// Generic per-cycle scheduler used as a differential test oracle.
    #[doc(hidden)]
    #[inline(never)]
    pub fn step_reference(&mut self, tick: Tick, gpio_in: u32) {
        debug_assert_eq!(self.cycle, V::Cycle::default());
        let effects = self.run_cycle(tick, gpio_in);
        V::commit(&mut self.irq_flags, effects);
    }
    #[inline]
    pub(super) fn run_cycle(&mut self, tick: Tick, gpio_in: u32) -> V::IrqOut {
        self.last_gpio_in = gpio_in;
        let mut pending = GpioPending::new();
        let mut due_mask = self.due_mask(tick);
        if self.needs_full_cycle && due_mask != 0 {
            for i in 0..4 {
                let mut write = GpioPending::new();
                if due_mask & (1 << i) != 0 {
                    self.step_sm(i, &mut write, gpio_in);
                }
                let held = self.sm[i].held();
                self.commit_gpio(&held);
                self.commit_gpio(&write);
            }
            return V::effects(std::mem::take(&mut self.cycle));
        }
        while due_mask != 0 {
            let i = due_mask.trailing_zeros() as usize;
            due_mask &= due_mask - 1;
            self.step_sm(i, &mut pending, gpio_in);
        }

        // Atomic GPIO commit: apply all accumulated pin changes at once
        self.commit_gpio(&pending);
        V::effects(std::mem::take(&mut self.cycle))
    }

    fn schedule_latch(&mut self, i: usize, raw: u16, done: bool) {
        if V::extension(&self.ext).is_some_and(|e| e.forced[i]) {
            let now = Tick(self.sm_next_due[i]);
            if done {
                self.resume_program(i, now);
                V::extension_mut(&mut self.ext).unwrap().forced[i] = false;
                self.refresh_scheduler();
            } else {
                self.sm_next_due[i] = now.0.saturating_add(1);
            }
            self.refresh_next_due();
            return;
        }
        if V::Port::V1
            && done
            && self.sm[i].stall.is_none()
            && let Some(d) = super::instruction::decode_v1(raw, self.sm_config[i].side_set)
        {
            self.sm[i].delay_remaining = d.delay;
        }
        self.schedule_next(i);
    }

    /// Step a single state machine for one SM-clock cycle.
    ///
    /// Each step_sm call consumes exactly one SM-clock cycle. The SM either:
    /// - Consumes a delay cycle (delay_remaining > 0)
    /// - Retries a stalled operation
    /// - Fetches and executes the next instruction
    ///
    /// After the cycle completes, schedule_next() determines the next due tick.
    #[inline(never)]
    fn step_sm(&mut self, sm_idx: usize, pending: &mut GpioPending, gpio_in: u32) {
        if let Some(ext) = V::extension(&self.ext) {
            V::port(&mut self.irq_flags, &mut self.cycle).configure(ext.sm[sm_idx]);
        }
        if V::Port::V1
            && (self.sm[sm_idx].delay_remaining > 0
                || matches!(
                    self.sm[sm_idx].stall,
                    Some(StallReason::IrqWait(_) | StallReason::ExecIrqWait { .. })
                ))
        {
            super::execute::refill(
                &mut self.sm[sm_idx],
                &self.sm_config[sm_idx],
                &mut self.fifo[sm_idx],
            );
        }
        if self.sm[sm_idx].delay_remaining > 0
            && !V::extension(&self.ext).is_some_and(|e| e.forced[sm_idx])
        {
            self.sm[sm_idx].delay_remaining -= 1;
            self.schedule_next(sm_idx);
            return;
        }

        let retry_push = V::Port::V1 && self.sm[sm_idx].stall == Some(StallReason::PushFull);
        if let Some(stall) = &self.sm[sm_idx].stall {
            match stall {
                StallReason::ExecStall(raw) => {
                    // EXEC stall: execute the latched instruction
                    let raw = *raw;
                    self.sm[sm_idx].stall = None;
                    let result = super::execute::exec_forced(
                        &mut self.sm[sm_idx],
                        &self.sm_config[sm_idx],
                        raw,
                        &mut self.fifo[sm_idx],
                        V::port(&mut self.irq_flags, &mut self.cycle),
                        pending,
                        gpio_in,
                        sm_idx as u8,
                    );
                    match result {
                        ExecResult::Ok => {
                            // ExecStall resolved: this cycle is consumed
                            self.schedule_latch(sm_idx, raw, true);
                            return;
                        }
                        ExecResult::OkRxDrop => {
                            self.fdebug |= 1 << sm_idx; // RXSTALL
                            self.schedule_latch(sm_idx, raw, true);
                            return;
                        }
                        ExecResult::Stall(ref reason) => {
                            // The forced instruction itself stalled (e.g., injected
                            // PULL block, WAIT, IRQ WAIT). Set FDEBUG bits and
                            // re-latch the original raw instruction for retry.
                            match reason {
                                StallReason::PullEmpty => {
                                    self.fdebug |= 1 << (24 + sm_idx); // TXSTALL
                                }
                                StallReason::PushFull => {
                                    self.fdebug |= 1 << sm_idx; // RXSTALL
                                }
                                _ => {}
                            }
                            if let StallReason::IrqWait(irq_num) = reason {
                                self.sm[sm_idx].stall = Some(StallReason::ExecIrqWait {
                                    raw,
                                    irq_num: *irq_num,
                                });
                            } else {
                                let raw = if V::Port::V1
                                    && raw >> 13 == 2
                                    && matches!(reason, StallReason::PushFull)
                                {
                                    0x8020 | (raw & 0x1f00)
                                } else {
                                    raw
                                };
                                self.sm[sm_idx].stall = Some(StallReason::ExecStall(raw));
                            }
                            self.schedule_latch(sm_idx, raw, false);
                            return;
                        }
                    }
                }
                StallReason::IrqWait(irq_num) => {
                    let irq_num = *irq_num;
                    if !V::port(&mut self.irq_flags, &mut self.cycle).raised(irq_num) {
                        // Flag cleared — resume: advance PC and apply delay
                        // from the original IRQ instruction (PC still points to it).
                        self.sm[sm_idx].stall = None;
                        let pc = self.sm[sm_idx].pc as usize;
                        let raw = self.instr_mem[pc & 0x1F];
                        if let Some(decoded) =
                            self.decode_at(pc & 0x1f, raw, self.sm_config[sm_idx].side_set)
                        {
                            self.sm[sm_idx].delay_remaining = decoded.delay;
                        }
                        super::execute::advance_pc(&mut self.sm[sm_idx], &self.sm_config[sm_idx]);
                        self.schedule_next(sm_idx);
                        return;
                    } else {
                        // Still waiting — consume cycle
                        self.schedule_next(sm_idx);
                        return;
                    }
                }
                StallReason::ExecIrqWait { irq_num, raw } => {
                    let raw = *raw;
                    let irq_num = *irq_num;
                    if !V::port(&mut self.irq_flags, &mut self.cycle).raised(irq_num) {
                        // Flag cleared — forced IRQ WAIT resolved.
                        self.sm[sm_idx].stall = None;
                        self.schedule_latch(sm_idx, raw, true);
                        return;
                    } else {
                        self.schedule_latch(sm_idx, raw, false);
                        return;
                    }
                }
                _ => {
                    // Other stalls (Wait, PushFull, PullEmpty): retry the same instruction
                    self.sm[sm_idx].stall = None;
                    // Fall through to re-execute the instruction at current PC
                }
            }
        }

        let pc = self.sm[sm_idx].pc as usize;
        let mut raw_instr = self.instr_mem[pc & 0x1F];
        if retry_push && raw_instr >> 13 == 2 {
            raw_instr = 0x8020 | (raw_instr & 0x1f00);
        }
        let decoded = match self.decode_at(pc & 0x1f, raw_instr, self.sm_config[sm_idx].side_set) {
            Some(d) => d,
            None => {
                // Invalid instruction: treat as NOP, advance PC
                super::execute::advance_pc(&mut self.sm[sm_idx], &self.sm_config[sm_idx]);
                self.schedule_next(sm_idx);
                return;
            }
        };
        let config = &self.sm_config[sm_idx];

        // Execute the instruction
        let result = super::execute::execute_instruction(
            &mut self.sm[sm_idx],
            config,
            &decoded,
            &mut self.fifo[sm_idx],
            V::port(&mut self.irq_flags, &mut self.cycle),
            pending,
            gpio_in,
            sm_idx as u8,
        );

        super::execute::apply_side_set(config, &decoded, pending);
        match result {
            ExecResult::Ok => {
                if !V::Port::V1 || self.sm[sm_idx].stall.is_none() {
                    self.sm[sm_idx].delay_remaining = decoded.delay;
                }
            }
            ExecResult::OkRxDrop => {
                // Non-blocking PUSH to full RX FIFO: data dropped, but PC advanced.
                // Set FDEBUG.RXSTALL per RP2040 datasheet.
                self.fdebug |= 1 << sm_idx; // RXSTALL
                self.sm[sm_idx].delay_remaining = decoded.delay;
            }
            ExecResult::Stall(reason) => {
                // Set FDEBUG stall sticky bits
                match &reason {
                    StallReason::PullEmpty => {
                        self.fdebug |= 1 << (24 + sm_idx); // TXSTALL
                    }
                    StallReason::PushFull => {
                        self.fdebug |= 1 << sm_idx; // RXSTALL
                    }
                    _ => {}
                }
                self.sm[sm_idx].stall = Some(reason);
                // Stalled: no delay applied, schedule retry
            }
        }

        self.schedule_next(sm_idx);
    }

    /// Schedule the next execution tick for a SM.
    ///
    /// Delay cycles and stall retries happen at SM clock rate (clkdiv period),
    /// not system clock rate. This matches RP2040 hardware where the SM clock
    /// gates all SM operations including delay and condition sampling.
    fn schedule_next(&mut self, sm_idx: usize) {
        // The single-SM cache path requires step() to schedule enabled SMs only.
        debug_assert!(self.ctrl & (1 << sm_idx) != 0);
        let current_due = self.sm_next_due[sm_idx];
        let period = self.clkdiv[sm_idx].period_ticks();
        let next = (Tick(current_due) + mimop::time::TickDelta(period)).0;
        self.sm_next_due[sm_idx] = next;
        if self.active_sm_count == 1 {
            self.next_due_cached = next;
        } else if self.next_due_cached == current_due {
            self.refresh_next_due();
        }
    }

    /// Reschedule a SM with a new period from current_tick.
    /// Called when CLKDIV is changed while the SM is running.
    pub(crate) fn reschedule_sm(&mut self, sm_idx: usize, current_tick: Tick, period: u64) {
        self.sm_next_due[sm_idx] = (current_tick + mimop::time::TickDelta(period)).0;
        self.refresh_next_due();
    }

    /// Commit accumulated GPIO changes to the block's output state.
    pub(super) fn refresh_scheduler(&mut self) {
        // A forced retry also requires the per-cycle scheduler, even with SM_ENABLE clear.
        self.needs_full_cycle = self.sm.iter().any(|sm| sm.output_control() & 1 != 0)
            || V::extension(&self.ext).is_some_and(|e| e.forced.contains(&true));
        self.active_sm_count = self.sm_next_due.iter().filter(|&&d| d != u64::MAX).count() as u8;
        self.single_fast = self.ctrl != 0 && self.active_sm_count == 1 && !self.needs_full_cycle;
    }
    pub(super) fn commit_forced(&mut self, i: usize, write: &GpioPending) {
        if !self.needs_full_cycle {
            self.commit_gpio(write);
            return;
        }
        for j in 0..4 {
            let held = self.sm[j].held();
            self.commit_gpio(&held);
            if i == j {
                self.commit_gpio(write);
            }
        }
    }

    pub(crate) fn commit_gpio(&mut self, pending: &GpioPending) {
        if pending.pin_mask != 0 {
            self.gpio_out =
                (self.gpio_out & !pending.pin_mask) | (pending.pin_values & pending.pin_mask);
        }
        if pending.pindir_mask != 0 {
            self.gpio_oe = (self.gpio_oe & !pending.pindir_mask)
                | (pending.pindir_values & pending.pindir_mask);
        }
    }
}

// ---------------------------------------------------------------------------
// PioSmSnapshot — compact, read-only per-SM view
// ---------------------------------------------------------------------------

/// Compact, read-only snapshot of one PIO state machine.
///
/// Returned by [`PioBlock::sm_snapshot`]. Captures the register-visible
/// view used by the system-level `SnapshotRecorder` — only fields
/// that change during normal SM operation. The bulky `instr_mem` (32×u16
/// per block) is **not** included so a per-tick recorder stays cheap;
/// callers that need the program can read it through the regular MMIO
/// path on demand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct PioSmSnapshot {
    /// Program counter (0..32).
    pub pc: u8,
    /// `SMx_CLKDIV` register value (int<<16 | frac<<8).
    pub clkdiv: u32,
    /// `SMx_EXECCTRL` register value.
    pub execctrl: u32,
    /// `SMx_SHIFTCTRL` register value.
    pub shiftctrl: u32,
    /// `SMx_PINCTRL` register value.
    pub pinctrl: u32,
    /// True if CTRL.SM_ENABLE for this SM is set.
    pub enabled: bool,
    /// TX FIFO occupancy (0..=8 when joined).
    pub tx_level: u8,
    /// RX FIFO occupancy (0..=8 when joined).
    pub rx_level: u8,
}

// ===========================================================================
// Tests
// ===========================================================================

impl<V: PioVersion> mimop::state::RestoreState for PioCore<V> {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "PioBlock state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
#[cfg(test)]
mod tests {
    use super::super::instruction::*;
    use super::*;

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    /// Encode a SET PINS instruction with given value and delay.
    fn encode_set_pins(value: u8, delay: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Set {
                destination: SetDestination::Pins,
                data: value & 0x1F,
            },
            delay,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    #[test]
    fn delay_deadlines_and_stall_retries() {
        let mut block = PioBlock::new();
        assert_eq!(block.next_non_delay_or_max(), u64::MAX);
        block.instr_mem[0] = encode_set_pins(1, 3);
        block.instr_mem[1] = 0x80a0; // PULL BLOCK
        block.clkdiv[0].int = 18;
        block.clkdiv[0].frac = 192;
        block.set_ctrl(1, Tick(0));
        block.step(Tick(18), 0);
        assert_eq!(block.next_non_delay_or_max(), 93);
        block.catch_up_delays_before(Tick(56), 1);
        assert_eq!(block.next_due(), Some(Tick(56)));
        assert_eq!(block.last_gpio_in(), 1);
        block.catch_up_delays_before(Tick(93), 2);
        assert_eq!(block.next_due(), Some(Tick(93)));
        assert_eq!(block.last_gpio_in(), 2);
        block.step(Tick(93), 3);
        assert!(block.sm[0].stall.is_some());
        block.catch_up_delays_before(Tick(94), 4);
        assert_eq!(block.last_gpio_in(), 3);
        assert_eq!(block.next_non_delay_or_max(), 112);
        block.set_ctrl(0, Tick(94));
        assert_eq!(block.next_non_delay_or_max(), u64::MAX);
    }

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn fast_span_matches_reference(
            program in prop::array::uniform32((0u8..16, any::<u16>())),
            i in 0usize..4,
            control in 0u8..128,
            (pc, top, bottom) in (0u8..32, 0u8..32, 0u8..32),
            (base, count) in (0u8..32, 0u8..=5),
            side in prop_oneof![Just(0u8), 1u8..=5],
            (optional, pindirs, autopull, cached) in any::<(bool, bool, bool, bool)>(),
            divider in (0u16..8, prop_oneof![Just(0u8), any::<u8>()]),
            tx in prop::collection::vec(any::<u32>(), 0..=4),
            warmup in 0usize..64,
            span in 0u64..128,
            (fixed, mask, input) in any::<(u32, u32, u32)>(),
        ) {
            let mut block = PioBlock::new();
            let side_set = SideSetConfig { count: side, optional: optional && (1..5).contains(&side) };
            for (addr, (kind, bits)) in program.into_iter().enumerate() {
                let data = bits & 31;
                let word = match kind {
                    0..=7 => 0xe000 | [0, 0x20, 0x40, 0x80][kind as usize % 4] | data,
                    8 => 0xe000 | (bits & 0x1f1f), // SET with delay/side-set
                    9 => 0x80a0, // PULL block
                    10 => 0x8080, // PULL noblock
                    11 => bits & 0xff, // JMP
                    12 => 0x2000 | (bits & 0x9f), // WAIT GPIO
                    13 => 0x4000 | data, // IN PINS
                    14 => 0x6000 | (bits & 63), // OUT PINS or X
                    _ => 0xa042, // NOP
                };
                block.instr_mem[addr] = word;
                if cached {
                    block.decode_at(addr, word, side_set);
                }
            }
            block.sm[i].pc = pc;
            block.sm[i].set_output_control(control);
            block.refresh_scheduler();
            let cfg = &mut block.sm_config[i];
            cfg.wrap_top = top;
            cfg.wrap_bottom = bottom;
            cfg.set_base = base;
            cfg.set_count = count;
            cfg.out_count = count;
            cfg.out_base = base;
            cfg.side_set = side_set;
            cfg.side_set_pindirs = pindirs;
            cfg.autopull = autopull;
            (block.clkdiv[i].int, block.clkdiv[i].frac) = divider;
            for word in tx {
                assert!(block.fifo[i].tx_push(word));
            }
            block.set_ctrl(1 << i, Tick(0));
            let pins = |out: u32, oe: u32| (fixed & !mask) | (((out & oe) | (input & !oe)) & mask);
            let step = |b: &mut PioBlock| {
                b.step_reference(b.next_due().unwrap(), pins(b.gpio_out(), b.gpio_oe()));
            };
            for _ in 0..warmup {
                step(&mut block);
            }
            let end = Tick(block.next_due_or_max() + span);
            let mut reference = block.clone();
            // The single-cycle path determines eligibility only, less the delays
            // and OUT instructions that spans leave to it. All expected state,
            // including the pre-commit pad sample, comes from the interpreter.
            let spans = |b: &PioBlock| {
                let sm = &b.sm[i];
                let opcode = b.instr_mem[usize::from(sm.pc & 31)] >> 13;
                control & 1 == 0 && sm.delay_remaining == 0 && matches!(opcode,4|7) && b.clone().try_fast_op(i)
            };
            while reference.next_due_or_max() <= end.0 {
                let mut expected = 0;
                while reference.next_due_or_max() <= end.0 && spans(&reference) {
                    step(&mut reference);
                    expected += 1;
                }
                prop_assert_eq!(block.run_fast_until(end, pins), expected);
                prop_assert_eq!(format!("{block:?}"), format!("{reference:?}"));
                if reference.next_due_or_max() <= end.0 {
                    step(&mut reference);
                    block.step(block.next_due().unwrap(), pins(block.gpio_out(), block.gpio_oe()));
                }
            }
            prop_assert_eq!(format!("{block:?}"), format!("{reference:?}"));
        }

        #[test]
        fn delay_catch_up_matches_step(
            program in proptest::array::uniform8((0u8..32, 0u8..32)),
            dividers in proptest::array::uniform4((0u16..10, prop_oneof![Just(0u8), any::<u8>()])),
            enabled in 1u32..16,
        ) {
            let mut block = PioBlock::new();
            for (word, (value, delay)) in block.instr_mem.iter_mut().zip(program) {
                *word = encode_set_pins(value, delay);
            }
            for (i, (int, frac)) in dividers.into_iter().enumerate() {
                block.clkdiv[i].int = int;
                block.clkdiv[i].frac = frac;
                block.sm_config[i].wrap_top = 7;
            }
            block.set_ctrl(enabled, Tick(0));
            let mut reference = block.clone();
            for pins in 1..=16 {
                let deadline = loop {
                    let due = reference.next_due().unwrap();
                    if (0..4).any(|i| {
                        reference.sm_next_due[i] == due.0 && reference.sm[i].delay_remaining == 0
                    }) {
                        break due;
                    }
                    reference.step(due, pins);
                };
                let first = block.next_due_or_max();
                assert_eq!(block.next_is_instruction_at(first), first == deadline.0);
                assert_eq!(block.next_non_delay_or_max(), deadline.0);
                block.catch_up_delays_before(deadline, pins);
                assert_eq!(format!("{block:?}"), format!("{reference:?}"));
                block.step(deadline, !pins);
                reference.step(deadline, !pins);
            }
        }
    }

    /// The decode cache must be re-keyed when only SIDE_EN (the optional
    /// flag) changes: 0xF801 is `set pins,1 side 1` with an optional 1-bit
    /// side-set, but `set pins,1 side 1 [8]` without the enable bit.
    #[test]
    fn decode_cache_keys_on_side_set_optional() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = 0xF801;
        block.sm_config[0].wrap_top = 0;
        block.sm_config[0].side_set = SideSetConfig {
            count: 1,
            optional: true,
        };
        block.set_ctrl(1, Tick(0));
        block.step(Tick(1), 0);
        assert_eq!(block.sm[0].delay_remaining, 0);
        block.sm_config[0].side_set.optional = false;
        block.step(Tick(2), 0);
        assert_eq!(block.sm[0].delay_remaining, 8);
    }

    fn check_fast_span(block: &mut PioBlock, end: Tick, expected: u64) {
        let pins = |out: u32, oe: u32| (out & oe) | (0x55aa_1234 & !oe);
        let mut reference = block.clone();
        let cycles = block.run_fast_until(end, pins);
        assert_eq!(cycles, expected);
        for _ in 0..cycles {
            let due = reference.next_due().unwrap();
            assert!(due <= end);
            reference.step_reference(due, pins(reference.gpio_out(), reference.gpio_oe()));
        }
        assert_eq!(format!("{block:?}"), format!("{reference:?}"));
    }

    #[test]
    fn single_sm_fast_span_matches_reference() {
        for (int, frac) in [(1, 0), (3, 0), (0, 0), (2, 173), (0, 128)] {
            let mut block = PioBlock::new();
            let program = [0xe083, 0xe001, 0xe02a, 0xe055, 0xe002, 0xe080];
            block.instr_mem[3..9].copy_from_slice(&program);
            block.sm[2].pc = 3;
            let cfg = &mut block.sm_config[2];
            cfg.wrap_bottom = 3;
            cfg.wrap_top = 8;
            cfg.set_base = 31;
            cfg.set_count = 2;
            block.clkdiv[2].int = int;
            block.clkdiv[2].frac = frac;
            block.set_ctrl(4, Tick(0));
            for _ in program {
                block.step_reference(block.next_due().unwrap(), 0);
            }
            for cycles in [1, 2, 5, 19, 32] {
                let mut end = block.next_due().unwrap();
                let mut div = block.clkdiv[2].clone();
                for _ in 1..cycles {
                    end.0 += div.period_ticks();
                }
                check_fast_span(&mut block, end, cycles);
                assert!(block.next_due().unwrap() > end);
            }
        }
    }

    #[test]
    fn fast_span_enters_wrap_range_and_revalidates_program() {
        for count in [0, 5] {
            let mut block = PioBlock::new();
            block.sm[0].pc = 29;
            let cfg = &mut block.sm_config[0];
            cfg.wrap_bottom = 30;
            cfg.wrap_top = 31;
            cfg.set_base = 30;
            cfg.set_count = count;
            block.instr_mem[29..].copy_from_slice(&[0xe09f, 0xe01f, 0xe000]);
            for pc in 29..32 {
                block.decode_at(pc, block.instr_mem[pc], SideSetConfig::none());
            }
            block.set_ctrl(1, Tick(0));
            check_fast_span(&mut block, Tick(8), 8);
            assert_eq!(block.sm[0].pc, 31);
            block.instr_mem[30] = 0xe00a;
            check_fast_span(&mut block, Tick(20), 1);
            block.step_reference(Tick(10), 0);
            check_fast_span(&mut block, Tick(20), 10);
        }
    }

    #[test]
    fn fast_span_stops_before_unsupported_cycle() {
        let mut block = PioBlock::new();
        block.instr_mem[..3].copy_from_slice(&[0xe081, 0xe001, 0x00c0]);
        block.set_ctrl(1, Tick(0));
        for pc in 0..3 {
            block.decode_at(pc, block.instr_mem[pc], SideSetConfig::none());
        }
        check_fast_span(&mut block, Tick(20), 2);
        assert_eq!(block.next_due(), Some(Tick(3)));
        check_fast_span(&mut block, Tick(20), 0);
        block.step_reference(Tick(3), 1);
        assert_eq!(block.sm[0].pc, 0);
        block.sm[0].delay_remaining = 1;
        check_fast_span(&mut block, Tick(20), 0);
        block.step_reference(Tick(4), 1);
        block.set_ctrl(3, Tick(4));
        check_fast_span(&mut block, Tick(20), 0);
    }

    #[test]
    fn fast_span_retries_empty_pull() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = 0x80a0;
        block.set_ctrl(1, Tick(0));
        block.step_reference(Tick(1), 0);
        block.fdebug = 0;
        check_fast_span(&mut block, Tick(19), 18);
        block.fifo[0].tx_push(42);
        check_fast_span(&mut block, Tick(30), 0);
    }

    #[test]
    fn single_sm_set_and_pull_retry_take_fast_path() {
        for raw in [encode_set_pins(1, 0), 0x80a0] {
            let mut block = PioBlock::new();
            block.instr_mem[0] = raw;
            block.sm_config[0].wrap_top = 0;
            block.set_ctrl(1, Tick(0));
            block.step_reference(Tick(1), 0);
            assert_eq!(block.next_due(), Some(Tick(2)));
            assert!(block.step_single_fast(0, 0x1234_5678));
            assert_eq!(block.last_gpio_in(), 0x1234_5678);
            assert_eq!(block.next_due(), Some(Tick(3)));
        }
    }

    #[test]
    fn autopull_wait_takes_fast_path_and_keeps_driving_its_side_set() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = 0x6021; // out x, 1 side 0
        block.sm_config[0].autopull = true;
        block.sm_config[0].side_set.count = 1;
        block.sm_config[0].sideset_base = 5;
        block.sm[0].osr_shift_count = 32;
        block.set_ctrl(1, Tick(0));
        block.step(Tick(1), 0);
        assert_eq!(block.sm[0].stall, Some(StallReason::PullEmpty));

        block.gpio_out = 0xff;
        block.fdebug = 0;
        assert!(block.try_fast_op(0));
        assert_eq!(block.gpio_out, 0xdf);
        assert_eq!(block.fdebug, 1 << 24);

        block.fifo[0].tx_push(1);
        assert!(!block.try_fast_op(0));
    }

    #[test]
    fn single_sm_integer_divider_matches_reference_and_preserves_fraction() {
        for int in [0, 3] {
            let make_block = || {
                let mut block = PioBlock::new();
                block.instr_mem[0] = encode_set_pins(1, 0);
                block.sm_config[0].wrap_top = 0;
                block.clkdiv[0].int = int;
                block.clkdiv[0].frac = 128;
                block.set_ctrl(1, Tick(0));
                block
            };
            let mut fast = make_block();
            let mut reference = make_block();
            // Build a nonzero accumulator, then hold it across integer
            // cycles before restoring the fractional divider.
            for frac in [128, 0, 0, 128, 128] {
                fast.clkdiv[0].frac = frac;
                reference.clkdiv[0].frac = frac;
                let due = fast.next_due().unwrap();
                assert_eq!(reference.next_due(), Some(due));
                fast.step(due, 0x1234);
                reference.step_reference(due, 0x1234);
                assert_eq!(fast.next_due(), reference.next_due());
                assert_eq!(fast.clkdiv[0].accum, reference.clkdiv[0].accum);
                assert_eq!(fast.gpio_out(), reference.gpio_out());
                assert_eq!(fast.sm[0].pc, reference.sm[0].pc);
            }
        }
    }

    /// Encode a JMP Always instruction.
    fn encode_jmp(address: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Jmp {
                condition: JmpCondition::Always,
                address: address & 0x1F,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    /// Encode a NOP (MOV Y, Y) with given delay.
    #[allow(dead_code)]
    fn encode_nop(delay: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Mov {
                destination: MovDestination::Y,
                op: MovOp::None,
                source: MovSource::Y,
            },
            delay,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    /// Encode PULL block.
    fn encode_pull_block() -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Pull {
                if_empty: false,
                block: true,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    /// Encode OUT PINS, bit_count.
    fn encode_out_pins(bit_count: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Out {
                destination: OutDestination::Pins,
                bit_count,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    /// Encode SET PINDIRS instruction.
    #[allow(dead_code)]
    fn encode_set_pindirs(value: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Set {
                destination: SetDestination::Pindirs,
                data: value & 0x1F,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    /// Encode IRQ SET (set flag).
    fn encode_irq_set(index: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Irq {
                clear: false,
                wait: false,
                relative: false,
                index,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    /// Encode IRQ CLEAR.
    fn encode_irq_clear(index: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Irq {
                clear: true,
                wait: false,
                relative: false,
                index,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    /// Create a PIO block with SM0 enabled at a given tick.
    fn setup_sm0(block: &mut PioBlock, tick: Tick) {
        block.set_ctrl(1, tick); // Enable SM0
    }

    #[test]
    fn direct_instruction_write_is_used_on_next_fetch() {
        let mut block = PioBlock::new();
        block.sm_config[0].set_count = 1;
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_jmp(0);
        setup_sm0(&mut block, Tick(0));
        block.step(Tick(1), 0);
        assert_eq!(block.gpio_out() & 1, 1);
        block.step(Tick(2), 0);
        block.instr_mem[0] = encode_set_pins(0, 0);
        block.step(Tick(3), 0);
        assert_eq!(block.gpio_out() & 1, 0);
    }

    #[test]
    fn direct_sideset_config_write_changes_same_instruction() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(0, 0) | (0b1_0001 << 8);
        block.sm_config[0].sideset_base = 2;
        setup_sm0(&mut block, Tick(0));

        block.sm_config[0].side_set = SideSetConfig {
            count: 1,
            optional: false,
        };
        block.step(Tick(1), 0);
        assert_eq!(block.gpio_out() & (1 << 2), 1 << 2);
        assert_eq!(block.sm[0].delay_remaining, 1);

        block.sm[0].pc = 0;
        block.sm[0].delay_remaining = 0;
        block.sm_config[0].side_set = SideSetConfig {
            count: 1,
            optional: true,
        };
        block.step(Tick(2), 0);
        assert_eq!(block.gpio_out() & (1 << 2), 0);
        assert_eq!(block.sm[0].delay_remaining, 1);

        block.sm[0].pc = 0;
        block.sm[0].delay_remaining = 0;
        block.sm_config[0].side_set = SideSetConfig {
            count: 0,
            optional: false,
        };
        block.step(Tick(3), 0);
        assert_eq!(block.sm[0].delay_remaining, 17);
    }

    #[test]
    fn irq_wait_resume_decodes_current_instruction() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_irq_set_wait_delay(0, 1);
        setup_sm0(&mut block, Tick(0));
        block.step(Tick(1), 0);
        assert!(matches!(block.sm[0].stall, Some(StallReason::IrqWait(0))));
        block.instr_mem[0] = encode_irq_set_wait_delay(0, 3);
        block.irq_flags &= !1;
        block.step(Tick(2), 0);
        assert_eq!(block.sm[0].delay_remaining, 3);
    }

    #[test]
    fn dreq_mask_tracks_fifo_boundaries_for_each_sm() {
        for i in 0..4 {
            let mut block = PioBlock::new();
            assert_eq!(block.dreq_mask(), 0x0f);
            for word in 0..4 {
                assert!(block.fifo[i].tx_push(word));
            }
            assert_eq!(block.dreq_mask(), 0x0f ^ (1 << i));
            assert!(block.fifo[i].rx_push(42));
            assert_eq!(block.fifo[i].tx_pop(), Some(0));
            assert_eq!(block.dreq_mask(), 0x0f | (1 << (4 + i)));
            assert_eq!(block.fifo[i].rx_pop(), Some(42));
            assert_eq!(block.dreq_mask(), 0x0f);
        }
    }

    #[test]
    fn next_due_tracks_all_schedule_changes() {
        fn check(block: &PioBlock) {
            let expected = (0..4)
                .filter(|&i| block.sm_enabled(i))
                .map(|i| Tick(block.sm_next_due[i]))
                .min();
            assert_eq!(block.next_due(), expected);
        }
        let mut block = PioBlock::new();
        for (i, div) in [2, 5, 3, 7].into_iter().enumerate() {
            block.clkdiv[i].int = div;
        }
        check(&block);
        block.set_ctrl(0b1111, Tick(0));
        check(&block);
        block.step(Tick(2), 0);
        check(&block);
        block.set_ctrl(0b1110, Tick(2));
        check(&block);
        block.set_ctrl(0b1110 | (1 << 9), Tick(3));
        check(&block);
        block.step(Tick(3), 0);
        check(&block);
        block.write_reg(
            super::super::registers::SM0_BASE + super::super::registers::SM_STRIDE,
            1 << 16,
            crate::write_kind::WriteKind::Normal,
            Tick(3),
        );
        check(&block);
        assert_eq!(block.next_due(), Some(Tick(4)));
        block.set_ctrl(0, Tick(4));
        check(&block);
    }

    #[test]
    fn due_scheduler_handles_disabled_skipped_shared_and_large_ticks() {
        let start = Tick((1u64 << 32) + 17);
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_set_pins(0, 0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;
        block.sm_config[1].set_base = 0;
        block.sm_config[1].set_count = 1;
        block.sm_config[2].set_base = 2;
        block.sm_config[2].set_count = 1;
        block.sm[1].pc = 1;
        block.sm[2].pc = 0;
        block.clkdiv[2].int = 3;

        assert_eq!(block.next_due(), None);
        block.step(start, 0x1234);
        assert_eq!(block.last_gpio_in(), 0x1234);
        assert_eq!(block.gpio_out(), 0);

        block.set_ctrl(0b0111, start);
        assert_eq!(block.next_due(), Some(Tick(start.0 + 1)));
        block.step(start, 0);
        assert_eq!(block.sm[0].pc, 0);
        assert_eq!(block.sm[1].pc, 1);
        assert_eq!(block.sm[2].pc, 0);

        // SM1's clear wins over SM0's set on the same pin.
        block.step(Tick(start.0 + 1), 0);
        assert_eq!(block.gpio_out() & 1, 0);
        assert_eq!(block.sm[0].pc, 1);
        assert_eq!(block.sm[1].pc, 2);
        assert_eq!(block.sm[2].pc, 0);
        assert_eq!(block.next_due(), Some(Tick(start.0 + 2)));

        // A call at SM2's due tick runs it even though the cached minimum is earlier.
        block.step(Tick(start.0 + 3), 0);
        assert_eq!(block.gpio_out() & 0b101, 0b100);
        assert_eq!(block.sm[0].pc, 1);
        assert_eq!(block.sm[1].pc, 2);
        assert_eq!(block.sm[2].pc, 1);

        block.set_ctrl(0, Tick(start.0 + 3));
        assert_eq!(block.next_due(), None);
        block.step(Tick(start.0 + 4), 0);
        assert_eq!(block.sm[0].pc, 1);
        assert_eq!(block.sm[1].pc, 2);
        assert_eq!(block.sm[2].pc, 1);
    }

    /// Step the block and return new gpio_out.
    fn step_and_get_gpio(block: &mut PioBlock, tick: Tick) -> u32 {
        block.step(tick, 0);
        block.gpio_out()
    }

    // -----------------------------------------------------------------------
    // Basic execution
    // -----------------------------------------------------------------------

    #[test]
    fn sm_disabled_does_not_execute() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        // SM0 not enabled — step should do nothing
        assert_eq!(block.next_due(), None);
        block.step(Tick(0), 0);
        assert_eq!(block.gpio_out(), 0);
    }

    #[test]
    fn single_sm_set_pins() {
        let mut block = PioBlock::new();
        // Program: SET PINS, 1
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_jmp(1); // infinite loop at 1
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        setup_sm0(&mut block, Tick(0));

        // SM0 should be due at tick 1 (clkdiv=1, period=1)
        assert_eq!(block.next_due(), Some(Tick(1)));

        // Step at tick 1: execute SET PINS, 1
        let gpio = step_and_get_gpio(&mut block, Tick(1));
        assert_eq!(gpio & 1, 1, "GPIO pin 0 should be set");
    }

    #[test]
    fn set_pins_different_base() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_jmp(1);
        block.sm_config[0].set_base = 5; // Pin 5
        block.sm_config[0].set_count = 1;

        setup_sm0(&mut block, Tick(0));
        let gpio = step_and_get_gpio(&mut block, Tick(1));
        assert_eq!(gpio & (1 << 5), 1 << 5, "GPIO pin 5 should be set");
        assert_eq!(gpio & !(1 << 5), 0, "Only pin 5 should be set");
    }

    // -----------------------------------------------------------------------
    // PC wrap
    // -----------------------------------------------------------------------

    #[test]
    fn pc_wrap_around() {
        let mut block = PioBlock::new();
        // Program at addresses 2-3 with wrap: wrap_bottom=2, wrap_top=3
        block.instr_mem[2] = encode_set_pins(1, 0);
        block.instr_mem[3] = encode_set_pins(0, 0);
        block.sm_config[0].wrap_bottom = 2;
        block.sm_config[0].wrap_top = 3;
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;
        block.sm[0].pc = 2;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: SET PINS, 1 (PC 2 → 3)
        step_and_get_gpio(&mut block, Tick(1));
        assert_eq!(block.gpio_out() & 1, 1);
        assert_eq!(block.sm[0].pc, 3);

        // Tick 2: SET PINS, 0 (PC 3 → wrap to 2)
        step_and_get_gpio(&mut block, Tick(2));
        assert_eq!(block.gpio_out() & 1, 0);
        assert_eq!(block.sm[0].pc, 2);

        // Tick 3: SET PINS, 1 again (back to PC 2)
        step_and_get_gpio(&mut block, Tick(3));
        assert_eq!(block.gpio_out() & 1, 1);
    }

    // -----------------------------------------------------------------------
    // Delay cycles
    // -----------------------------------------------------------------------

    #[test]
    fn delay_cycles() {
        let mut block = PioBlock::new();
        // SET PINS, 1 [2] — 2 delay cycles after execution
        // With clkdiv=1: instruction executes at tick 1, then 2 delay cycles
        // at ticks 2 and 3, next instruction at tick 4.
        // Total: 1 (exec) + 2 (delay) = 3 SM-clock cycles before next instruction.
        block.instr_mem[0] = encode_set_pins(1, 2);
        block.instr_mem[1] = encode_set_pins(0, 0);
        block.instr_mem[2] = encode_jmp(2);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: execute SET PINS, 1 — sets delay_remaining=2
        block.step(Tick(1), 0);
        assert_eq!(block.gpio_out() & 1, 1);
        assert_eq!(block.sm[0].delay_remaining, 2);

        // Tick 2: delay cycle 1 (delay_remaining: 2 → 1)
        block.step(Tick(2), 0);
        assert_eq!(block.sm[0].delay_remaining, 1);
        // GPIO still shows SET PINS 1 — no new instruction executed
        assert_eq!(block.gpio_out() & 1, 1);

        // Tick 3: delay cycle 2 (delay_remaining: 1 → 0)
        block.step(Tick(3), 0);
        assert_eq!(block.sm[0].delay_remaining, 0);
        // Still no new instruction — delay consumed the cycle
        assert_eq!(block.gpio_out() & 1, 1);

        // Tick 4: execute SET PINS, 0
        block.step(Tick(4), 0);
        assert_eq!(block.gpio_out() & 1, 0);
    }

    #[test]
    fn delay_with_clkdiv_2() {
        let mut block = PioBlock::new();
        // SET PINS, 1 [1] — 1 delay cycle
        // With clkdiv=2: exec at tick 2, delay at tick 4, next instr at tick 6
        block.instr_mem[0] = encode_set_pins(1, 1);
        block.instr_mem[1] = encode_set_pins(0, 0);
        block.instr_mem[2] = encode_jmp(2);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;
        block.clkdiv[0] = ClkDiv {
            int: 2,
            frac: 0,
            accum: 0,
        };

        setup_sm0(&mut block, Tick(0));

        // Tick 2: execute SET PINS, 1
        assert_eq!(block.next_due(), Some(Tick(2)));
        block.step(Tick(2), 0);
        assert_eq!(block.gpio_out() & 1, 1);
        assert_eq!(block.sm[0].delay_remaining, 1);

        // Tick 4: delay cycle (at SM clock rate = clkdiv 2)
        assert_eq!(block.next_due(), Some(Tick(4)));
        block.step(Tick(4), 0);
        assert_eq!(block.sm[0].delay_remaining, 0);

        // Tick 6: execute SET PINS, 0
        assert_eq!(block.next_due(), Some(Tick(6)));
        block.step(Tick(6), 0);
        assert_eq!(block.gpio_out() & 1, 0);
    }

    // -----------------------------------------------------------------------
    // Clock divider
    // -----------------------------------------------------------------------

    #[test]
    fn clkdiv_half_speed() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_set_pins(0, 0);
        block.instr_mem[2] = encode_jmp(0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;
        block.clkdiv[0] = ClkDiv {
            int: 2,
            frac: 0,
            accum: 0,
        };

        setup_sm0(&mut block, Tick(0));

        // With clkdiv=2, first execution at tick 2
        assert_eq!(block.next_due(), Some(Tick(2)));

        block.step(Tick(2), 0);
        assert_eq!(block.gpio_out() & 1, 1);

        // Next execution at tick 4
        assert_eq!(block.next_due(), Some(Tick(4)));
    }

    #[test]
    fn clkdiv_fractional() {
        // ClkDiv int=1, frac=128 → period alternates 1, 2, 1, 2, ...
        // (frac=128 = 0.5, so average period = 1.5)
        let mut div = ClkDiv {
            int: 1,
            frac: 128,
            accum: 0,
        };

        let p1 = div.period_ticks();
        let p2 = div.period_ticks();
        let p3 = div.period_ticks();
        let p4 = div.period_ticks();

        // First call: accum=0+128=128 < 256, period=1
        assert_eq!(p1, 1);
        // Second call: accum=128+128=256 >= 256, period=2, accum=0
        assert_eq!(p2, 2);
        // Third: accum=0+128=128, period=1
        assert_eq!(p3, 1);
        // Fourth: accum=128+128=256, period=2
        assert_eq!(p4, 2);
    }

    #[test]
    fn clkdiv_fractional_carry_sequences() {
        for (integer, fraction) in [(1u16, 0x40u8), (3, 0xC0), (2, 0x55)] {
            let mut div = ClkDiv {
                int: integer,
                frac: fraction,
                accum: 0,
            };
            let mut total = 0u64;
            for k in 0..(3 * 256u64) {
                let expected =
                    integer as u64 + ((k + 1) * fraction as u64 / 256 - k * fraction as u64 / 256);
                let actual = div.period_ticks();
                assert_eq!(
                    actual, expected,
                    "int={integer} frac={fraction:#x} call={k}"
                );
                if k < 256 {
                    total += actual;
                }
            }
            assert_eq!(total, 256 * integer as u64 + fraction as u64);
        }
    }

    #[test]
    fn next_due_and_pc_with_multiple_clocked_sms() {
        for dividers in [
            vec![(1u16, 0u8), (3, 0)],
            vec![(2, 0), (5, 0x55), (7, 0xC0)],
        ] {
            let mut block = PioBlock::new();
            block.instr_mem[0] = 0xE021; // SET X, 1
            block.instr_mem[1] = encode_jmp(0);
            let mut enabled = 0u32;
            for (i, &(integer, fraction)) in dividers.iter().enumerate() {
                block.clkdiv[i].int = integer;
                block.clkdiv[i].frac = fraction;
                block.sm_config[i].wrap_top = 1;
                enabled |= 1 << i;
            }
            block.set_ctrl(enabled, Tick(0));
            let mut counts = vec![0u64; dividers.len()];
            for tick in 0..2000u64 {
                block.step(Tick(tick), 0);
                for (i, &(integer, fraction)) in dividers.iter().enumerate() {
                    let due = |n: u64| n * integer as u64 + n * fraction as u64 / 256;
                    if due(counts[i] + 1) <= tick {
                        counts[i] += 1;
                    }
                    assert_eq!(block.sm[i].pc, (counts[i] % 2) as u8, "SM{i} tick={tick}");
                }
                let expected = dividers
                    .iter()
                    .enumerate()
                    .map(|(i, &(integer, fraction))| {
                        let n = counts[i] + 1;
                        Tick(n * integer as u64 + n * fraction as u64 / 256)
                    })
                    .min();
                assert_eq!(
                    block.next_due(),
                    expected,
                    "tick={tick} dividers={dividers:?}"
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // Multiple SMs — atomic GPIO commit
    // -----------------------------------------------------------------------

    #[test]
    fn two_sms_atomic_gpio_commit() {
        let mut block = PioBlock::new();
        // SM0: SET PINS, 1 on pin 0
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        // SM1: SET PINS, 1 on pin 5 (program at address 4)
        block.instr_mem[4] = encode_set_pins(1, 0);
        block.sm[1].pc = 4;
        block.sm_config[1].set_base = 5;
        block.sm_config[1].set_count = 1;

        // Enable both SMs
        block.set_ctrl(0x03, Tick(0)); // SM0 + SM1

        // Both due at tick 1
        assert_eq!(block.next_due(), Some(Tick(1)));

        block.step(Tick(1), 0);

        // Both pins should be set atomically
        assert_eq!(block.gpio_out() & (1 << 0), 1, "SM0: pin 0");
        assert_eq!(block.gpio_out() & (1 << 5), 1 << 5, "SM1: pin 5");
    }

    #[test]
    fn two_sms_different_clkdiv() {
        let mut block = PioBlock::new();
        // SM0 at clkdiv=1: SET PINS, 1 on pin 0
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_jmp(1);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        // SM1 at clkdiv=2: SET PINS, 1 on pin 1
        block.instr_mem[4] = encode_set_pins(1, 0);
        block.instr_mem[5] = encode_jmp(5);
        block.sm[1].pc = 4;
        block.sm_config[1].set_base = 1;
        block.sm_config[1].set_count = 1;
        block.clkdiv[1] = ClkDiv {
            int: 2,
            frac: 0,
            accum: 0,
        };

        block.set_ctrl(0x03, Tick(0));

        // Tick 1: SM0 executes (due at 1), SM1 not yet (due at 2)
        block.step(Tick(1), 0);
        assert_eq!(block.gpio_out() & 1, 1, "SM0 executed");
        assert_eq!(block.gpio_out() & 2, 0, "SM1 not yet");

        // Tick 2: SM0 due again, SM1 now due
        block.step(Tick(2), 0);
        assert_eq!(block.gpio_out() & 2, 2, "SM1 executed at tick 2");
    }

    // -----------------------------------------------------------------------
    // FIFO interaction
    // -----------------------------------------------------------------------

    #[test]
    fn pull_stall_and_resume() {
        let mut block = PioBlock::new();
        // Program: PULL block, OUT PINS 32, JMP 0
        block.instr_mem[0] = encode_pull_block();
        block.instr_mem[1] = encode_out_pins(32);
        block.instr_mem[2] = encode_jmp(0);
        block.sm_config[0].out_base = 0;
        block.sm_config[0].out_count = 32;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: PULL with empty TX FIFO → stall
        block.step(Tick(1), 0);
        assert!(block.sm[0].stall.is_some(), "should stall on empty TX");

        // Tick 2: still stalled (no data in FIFO)
        block.step(Tick(2), 0);
        assert!(block.sm[0].stall.is_some(), "still stalled");

        // Push data to TX FIFO
        block.fifo[0].tx_push(0xDEADBEEF);

        // Tick 3: PULL retry succeeds — this cycle is consumed by the PULL
        block.step(Tick(3), 0);
        assert!(block.sm[0].stall.is_none(), "stall resolved");
        assert_eq!(block.sm[0].pc, 1, "PC advanced to OUT instruction");

        // Tick 4: OUT PINS 32 — output data to GPIO
        block.step(Tick(4), 0);
        assert_eq!(block.gpio_out(), 0xDEADBEEF);
    }

    // -----------------------------------------------------------------------
    // IRQ flag interaction between SMs
    // -----------------------------------------------------------------------

    #[test]
    fn irq_flag_set_by_sm0_visible_to_sm1() {
        let mut block = PioBlock::new();
        // SM0: IRQ SET 0 (set flag 0)
        block.instr_mem[0] = encode_irq_set(0);
        block.instr_mem[1] = encode_jmp(1);

        // SM1: IRQ CLEAR 0
        block.instr_mem[4] = encode_irq_clear(0);
        block.instr_mem[5] = encode_jmp(5);
        block.sm[1].pc = 4;

        block.set_ctrl(0x03, Tick(0)); // Both SMs enabled

        // Tick 1: SM0 sets flag 0, SM1 clears flag 0 (SM0 first, then SM1)
        block.step(Tick(1), 0);
        // SM0 sets flag, SM1 clears it — final state should be cleared
        assert_eq!(
            block.irq_flags & 1,
            0,
            "SM1 should have cleared the flag SM0 set"
        );
    }

    // -----------------------------------------------------------------------
    // Side-set
    // -----------------------------------------------------------------------

    #[test]
    fn side_set_applied_before_instruction() {
        let mut block = PioBlock::new();

        // Program: NOP side 1 (side-set pin = pin 10)
        // With 1 side-set bit (non-optional): bit[12] = side-set value
        let ss_config = SideSetConfig {
            count: 1,
            optional: false,
        };
        let raw = super::super::instruction::encode(
            &PioInstruction {
                opcode: Opcode::Mov {
                    destination: MovDestination::Y,
                    op: MovOp::None,
                    source: MovSource::Y,
                },
                delay: 0,
                side_set: Some(1),
            },
            ss_config,
        );
        block.instr_mem[0] = raw;
        block.instr_mem[1] = encode_jmp(1); // need to use no-sideset encoding for this
        // Actually JMP at addr 1 won't have side-set configured properly.
        // Let's use wrap instead.
        block.sm_config[0].wrap_top = 0;
        block.sm_config[0].wrap_bottom = 0;
        block.sm_config[0].side_set = ss_config;
        block.sm_config[0].sideset_base = 10;

        setup_sm0(&mut block, Tick(0));

        block.step(Tick(1), 0);
        assert_eq!(
            block.gpio_out() & (1 << 10),
            1 << 10,
            "side-set should set pin 10"
        );
    }

    // -----------------------------------------------------------------------
    // Enable/disable transitions
    // -----------------------------------------------------------------------

    #[test]
    fn disable_sm_stops_execution() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_jmp(0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        setup_sm0(&mut block, Tick(0));
        block.step(Tick(1), 0);
        assert_eq!(block.gpio_out() & 1, 1);

        // Disable SM0
        block.set_ctrl(0, Tick(2));
        assert_eq!(block.next_due(), None);
    }

    #[test]
    fn re_enable_sm_resumes_from_current_pc() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_set_pins(0, 0);
        block.instr_mem[2] = encode_jmp(0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: SET PINS 1, PC→1
        block.step(Tick(1), 0);
        assert_eq!(block.sm[0].pc, 1);

        // Disable and re-enable at tick 5
        // SM_ENABLE only — state is preserved (no SM_RESTART)
        block.set_ctrl(0, Tick(2));
        block.set_ctrl(1, Tick(5));

        // SM should resume from PC=1 (state preserved)
        assert_eq!(block.sm[0].pc, 1);
        let due = block.next_due().unwrap();

        // Step at due tick: SET PINS 0
        block.step(due, 0);
        assert_eq!(block.gpio_out() & 1, 0, "should execute SET PINS 0 at PC=1");
    }

    #[test]
    fn sm_restart_resets_state() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_set_pins(0, 0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;
        block.sm_config[0].wrap_bottom = 0;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: execute SET PINS 1, PC→1
        block.step(Tick(1), 0);
        assert_eq!(block.sm[0].pc, 1);
        block.sm[0].x = 42;
        block.sm[0].isr = 0xFF;
        block.fifo[0].tx_push(123);

        // SM_RESTART via CTRL bits[7:4]
        // Per RP2040: resets shift counters, stall, delay.
        // Does NOT reset PC, X, Y, ISR/OSR data, or FIFOs.
        block.set_ctrl(0x11, Tick(2)); // SM0 enabled + SM0 restart
        assert_eq!(block.sm[0].pc, 1, "PC is preserved by SM_RESTART");
        assert_eq!(block.sm[0].x, 42, "X register is preserved");
        assert_eq!(block.sm[0].isr, 0, "ISR data is cleared by SM_RESTART");
        assert!(!block.fifo[0].tx_empty(), "FIFO is preserved by SM_RESTART");
        assert_eq!(block.sm[0].isr_shift_count, 0, "ISR shift count reset");
        assert_eq!(block.sm[0].osr_shift_count, 32, "OSR shift count reset");
    }

    #[test]
    fn disable_preserves_stall_state() {
        let mut block = PioBlock::new();
        // PULL block — will stall on empty FIFO
        block.instr_mem[0] = encode_pull_block();
        block.sm_config[0].set_base = 0;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: PULL stalls
        block.step(Tick(1), 0);
        assert!(block.sm[0].stall.is_some());

        // Disable — stall state is preserved
        block.set_ctrl(0, Tick(2));
        assert!(
            block.sm[0].stall.is_some(),
            "stall should be preserved on disable"
        );

        // Re-enable — still stalled
        block.set_ctrl(1, Tick(5));
        let due = block.next_due().unwrap();

        // Without data, should still stall
        block.step(due, 0);
        assert!(block.sm[0].stall.is_some(), "still stalled after re-enable");
    }

    // -----------------------------------------------------------------------
    // ClkDiv unit tests
    // -----------------------------------------------------------------------

    #[test]
    fn clkdiv_int_zero_is_65536() {
        let mut div = ClkDiv {
            int: 0,
            frac: 0,
            accum: 0,
        };
        assert_eq!(div.period_ticks(), 65536);
    }

    #[test]
    fn clkdiv_int_one_frac_zero() {
        let mut div = ClkDiv::default();
        assert_eq!(div.period_ticks(), 1);
        assert_eq!(div.period_ticks(), 1);
    }

    // -----------------------------------------------------------------------
    // OUT EXEC / MOV EXEC at block level
    // -----------------------------------------------------------------------

    /// Encode OUT EXEC, bit_count.
    fn encode_out_exec(bit_count: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Out {
                destination: OutDestination::Exec,
                bit_count,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    #[test]
    fn out_exec_separated_by_one_cycle() {
        let mut block = PioBlock::new();
        // Program: PULL block, OUT EXEC 32, JMP 2 (loop)
        // The OUT EXEC will shift out the instruction from OSR and
        // latch it as ExecStall. Next cycle executes the latched instruction.
        block.instr_mem[0] = encode_pull_block();
        block.instr_mem[1] = encode_out_exec(32);
        block.instr_mem[2] = encode_jmp(2); // loop
        block.sm_config[0].out_base = 0;
        block.sm_config[0].out_count = 1;
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        // Push a SET PINS 1 instruction into TX FIFO
        let set_pins_1 = encode_set_pins(1, 0);
        block.fifo[0].tx_push(set_pins_1 as u32);

        setup_sm0(&mut block, Tick(0));

        // Tick 1: PULL succeeds (data in FIFO)
        block.step(Tick(1), 0);
        assert_eq!(block.sm[0].pc, 1, "PC at OUT EXEC");

        // Tick 2: OUT EXEC 32 — shifts out SET PINS 1, latches as ExecStall
        block.step(Tick(2), 0);
        assert!(block.sm[0].stall.is_some(), "should have ExecStall");
        assert_eq!(block.sm[0].pc, 2, "PC advanced past OUT EXEC");
        // GPIO should NOT be set yet — the exec'd instruction runs next cycle
        assert_eq!(block.gpio_out() & 1, 0, "SET PINS 1 not yet executed");

        // Tick 3: execute the latched SET PINS 1
        block.step(Tick(3), 0);
        assert!(block.sm[0].stall.is_none(), "ExecStall resolved");
        assert_eq!(block.gpio_out() & 1, 1, "SET PINS 1 executed");
        // PC should still be at 2 (exec_forced doesn't advance PC)
        assert_eq!(block.sm[0].pc, 2);

        // Tick 4: execute JMP 2 (loop)
        block.step(Tick(4), 0);
        assert_eq!(block.sm[0].pc, 2);
    }

    // -----------------------------------------------------------------------
    // IRQ WAIT resume timing
    // -----------------------------------------------------------------------

    /// Encode IRQ SET WAIT (set flag and wait for it to clear).
    fn encode_irq_set_wait(index: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Irq {
                clear: false,
                wait: true,
                relative: false,
                index,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    #[test]
    fn irq_wait_resume_consumes_cycle() {
        let mut block = PioBlock::new();
        // SM0: IRQ SET WAIT 3, SET PINS 1
        block.instr_mem[0] = encode_irq_set_wait(3);
        block.instr_mem[1] = encode_set_pins(1, 0);
        block.instr_mem[2] = encode_jmp(2);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: IRQ SET WAIT 3 — sets flag 3, stalls waiting for clear
        block.step(Tick(1), 0);
        assert!(block.sm[0].stall.is_some());
        assert_eq!(block.irq_flags & (1 << 3), 1 << 3, "flag 3 set");

        // Clear flag 3 externally (simulating another SM or CPU clearing it)
        block.irq_flags &= !(1 << 3);

        // Tick 2: IRQ WAIT resume — this cycle is consumed by the resume
        // PC advances, but SET PINS 1 does NOT execute yet
        block.step(Tick(2), 0);
        assert!(block.sm[0].stall.is_none());
        assert_eq!(block.sm[0].pc, 1, "PC advanced past WAIT");
        assert_eq!(block.gpio_out() & 1, 0, "SET PINS 1 not yet executed");

        // Tick 3: SET PINS 1 executes
        block.step(Tick(3), 0);
        assert_eq!(block.gpio_out() & 1, 1, "SET PINS 1 executed");
    }

    #[test]
    fn irq_wait_stays_stalled_until_cleared() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_irq_set_wait(0);
        block.instr_mem[1] = encode_set_pins(1, 0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: stall
        block.step(Tick(1), 0);
        assert!(block.sm[0].stall.is_some());

        // Tick 2-4: still stalled (flag not cleared)
        for t in 2..=4 {
            block.step(Tick(t), 0);
            assert!(block.sm[0].stall.is_some(), "still stalled at tick {}", t);
        }

        // Clear and resume
        block.irq_flags &= !(1 << 0);
        block.step(Tick(5), 0);
        assert!(block.sm[0].stall.is_none());
    }

    // -----------------------------------------------------------------------
    // P1: ExecStall preserves latched instruction on re-stall
    // -----------------------------------------------------------------------

    /// Encode WAIT 1 GPIO n (will stall if pin is low).
    fn encode_wait_gpio_high(gpio_num: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Wait {
                polarity: true,
                source: WaitSource::Gpio,
                index: gpio_num,
                relative: false,
            },
            delay: 0,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    #[test]
    fn exec_stall_preserves_latched_instruction_on_restall() {
        let mut block = PioBlock::new();
        // Program: PULL block, OUT EXEC 32, SET PINS 1, JMP 3
        // We'll inject a "WAIT 1 GPIO 0" which will stall because GPIO0=0.
        block.instr_mem[0] = encode_pull_block();
        block.instr_mem[1] = encode_out_exec(32);
        block.instr_mem[2] = encode_set_pins(1, 0);
        block.instr_mem[3] = encode_jmp(3);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        // Push WAIT 1 GPIO 0 into TX FIFO
        let wait_instr = encode_wait_gpio_high(0);
        block.fifo[0].tx_push(wait_instr as u32);

        setup_sm0(&mut block, Tick(0));

        // Tick 1: PULL succeeds
        block.step(Tick(1), 0);
        assert_eq!(block.sm[0].pc, 1);

        // Tick 2: OUT EXEC 32 — latches WAIT 1 GPIO 0 as ExecStall
        block.step(Tick(2), 0);
        assert!(matches!(block.sm[0].stall, Some(StallReason::ExecStall(_))));
        assert_eq!(block.sm[0].pc, 2, "PC advanced past OUT EXEC");

        // Tick 3: try to execute WAIT 1 GPIO 0 — GPIO0=0, so stalls again
        block.step(Tick(3), 0);
        // Must still be ExecStall with the WAIT instruction, NOT fetching instr_mem[2]
        assert!(
            matches!(block.sm[0].stall, Some(StallReason::ExecStall(_))),
            "must re-latch the WAIT instruction, not lose it"
        );
        assert_eq!(block.sm[0].pc, 2, "PC unchanged — still waiting");

        // Tick 4: set GPIO0=1, retry succeeds
        block.step(Tick(4), 1); // gpio_in bit 0 = 1
        assert!(block.sm[0].stall.is_none(), "WAIT resolved");
        // PC still at 2 (exec_forced doesn't advance)
        assert_eq!(block.sm[0].pc, 2);

        // Tick 5: execute SET PINS 1 at PC=2
        block.step(Tick(5), 1);
        assert_eq!(block.gpio_out() & 1, 1, "SET PINS 1 from instr_mem[2]");
    }

    // -----------------------------------------------------------------------
    // P2: IRQ WAIT with delay applies delay on resume
    // -----------------------------------------------------------------------

    /// Encode IRQ SET WAIT with a delay.
    fn encode_irq_set_wait_delay(index: u8, delay: u8) -> u16 {
        let instr = PioInstruction {
            opcode: Opcode::Irq {
                clear: false,
                wait: true,
                relative: false,
                index,
            },
            delay,
            side_set: None,
        };
        super::super::instruction::encode(&instr, SideSetConfig::none())
    }

    #[test]
    fn irq_wait_with_delay_applies_delay_on_resume() {
        let mut block = PioBlock::new();
        // IRQ SET WAIT 0 [2] — stalls, then when resolved, 2 delay cycles
        block.instr_mem[0] = encode_irq_set_wait_delay(0, 2);
        block.instr_mem[1] = encode_set_pins(1, 0);
        block.instr_mem[2] = encode_jmp(2);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;

        setup_sm0(&mut block, Tick(0));

        // Tick 1: IRQ SET WAIT 0 [2] — stalls
        block.step(Tick(1), 0);
        assert!(block.sm[0].stall.is_some());

        // Clear flag
        block.irq_flags &= !(1 << 0);

        // Tick 2: resume — applies delay=2
        block.step(Tick(2), 0);
        assert!(block.sm[0].stall.is_none());
        assert_eq!(
            block.sm[0].delay_remaining, 2,
            "delay from IRQ WAIT should be applied"
        );
        assert_eq!(block.sm[0].pc, 1, "PC advanced");

        // Tick 3: delay cycle 1
        block.step(Tick(3), 0);
        assert_eq!(block.sm[0].delay_remaining, 1);
        assert_eq!(block.gpio_out() & 1, 0, "SET PINS 1 not yet");

        // Tick 4: delay cycle 2
        block.step(Tick(4), 0);
        assert_eq!(block.sm[0].delay_remaining, 0);

        // Tick 5: SET PINS 1
        block.step(Tick(5), 0);
        assert_eq!(block.gpio_out() & 1, 1, "SET PINS 1 executed after delay");
    }

    // -----------------------------------------------------------------------
    // P3: CLKDIV_RESTART re-phases sm_next_due
    // -----------------------------------------------------------------------

    #[test]
    fn clkdiv_restart_rephases_enabled_sm() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_set_pins(1, 0);
        block.instr_mem[1] = encode_jmp(0);
        block.sm_config[0].set_base = 0;
        block.sm_config[0].set_count = 1;
        block.clkdiv[0] = ClkDiv {
            int: 10,
            frac: 0,
            accum: 0,
        };

        // Enable SM0 at tick 0 — first due at tick 10
        setup_sm0(&mut block, Tick(0));
        assert_eq!(block.next_due(), Some(Tick(10)));

        // At tick 5, CLKDIV_RESTART for SM0: bit8 = SM0 clkdiv restart
        // SM0 enabled (bit0) + clkdiv restart SM0 (bit8)
        block.set_ctrl(0x101, Tick(5));

        // Next due should be re-phased from tick 5 + period(10) = tick 15
        assert_eq!(
            block.next_due(),
            Some(Tick(15)),
            "CLKDIV_RESTART should re-phase from current_tick"
        );
    }

    // -----------------------------------------------------------------------
    // Optimization invariant: active_sm_count tracks SM enable/disable
    // -----------------------------------------------------------------------

    #[test]
    fn active_sm_count_tracks_enable_disable() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_jmp(0); // infinite loop

        // Initially no SMs enabled
        assert_eq!(block.next_due(), None, "no SMs enabled → next_due None");

        // Enable SM0
        block.set_ctrl(0x01, Tick(0));
        assert!(block.next_due().is_some(), "SM0 enabled → next_due Some");

        // Enable SM1 as well (bits 0 and 1)
        block.set_ctrl(0x03, Tick(0));
        assert!(
            block.next_due().is_some(),
            "SM0+SM1 enabled → next_due Some"
        );

        // Disable SM0, keep SM1 (bit 1 only)
        block.set_ctrl(0x02, Tick(0));
        assert!(
            block.next_due().is_some(),
            "SM1 still enabled → next_due Some"
        );

        // Disable SM1 too (all disabled)
        block.set_ctrl(0x00, Tick(0));
        assert_eq!(
            block.next_due(),
            None,
            "all SMs disabled → next_due must return None"
        );
    }

    #[test]
    fn next_due_none_after_all_four_sms_disable() {
        let mut block = PioBlock::new();
        block.instr_mem[0] = encode_jmp(0);

        // Enable all 4 SMs (bits 0-3)
        block.set_ctrl(0x0F, Tick(0));
        assert!(block.next_due().is_some(), "4 SMs enabled");

        // Disable all at once
        block.set_ctrl(0x00, Tick(0));
        assert_eq!(
            block.next_due(),
            None,
            "all 4 SMs disabled → active_sm_count must be 0"
        );
    }
}

#[cfg(test)]
#[path = "properties.rs"]
mod properties;
