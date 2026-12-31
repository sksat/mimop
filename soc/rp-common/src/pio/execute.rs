/// PIO instruction execution engine.
///
/// Executes decoded PIO instructions on a single state machine (`SmState`).
/// No scheduling logic — this module is pure state-machine manipulation.
///
/// Reference: RP2040 Datasheet §3.4.10 (instruction set details)
use super::instruction::*;

// ---------------------------------------------------------------------------
// Core data structures
// ---------------------------------------------------------------------------

/// PIO state machine execution state.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SmState {
    /// Program counter (0-31).
    pub pc: u8,
    /// Scratch register X.
    pub x: u32,
    /// Scratch register Y.
    pub y: u32,
    /// Input shift register.
    pub isr: u32,
    /// Output shift register.
    pub osr: u32,
    /// Number of bits shifted into ISR since last PUSH (0-32).
    pub isr_shift_count: u8,
    /// Number of bits shifted out of OSR since last PULL (0-32).
    pub osr_shift_count: u8,
    /// Whether the OSR has been loaded at least once (for autopull threshold check).
    /// After PULL or autopull, this is true. Reset to false on SM enable.
    pub osr_loaded: bool,
    /// Remaining delay cycles (0 = no delay pending).
    pub delay_remaining: u8,
    /// Whether SM is enabled (CTRL SM_ENABLE).
    #[serde(skip)]
    pub enabled: bool,
    output: Option<Box<PinOutput>>,
    /// Current stall reason, if any.
    pub stall: Option<StallReason>,
}

impl Default for SmState {
    fn default() -> Self {
        Self {
            output: None,
            pc: 0,
            x: 0,
            y: 0,
            isr: 0,
            osr: 0,
            isr_shift_count: 0,
            osr_shift_count: 32,
            osr_loaded: false,
            delay_remaining: 0,
            enabled: false,
            stall: None,
        }
    }
}

#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
struct PinOutput {
    control: u8,
    held: GpioPending,
}
impl SmState {
    pub(super) fn output_control(&self) -> u8 {
        self.output.as_ref().map_or(0, |p| p.control)
    }
    pub(super) fn set_output_control(&mut self, bits: u8) {
        if bits == 0 {
            self.output = None;
            return;
        }
        self.output.get_or_insert_default().control = bits;
        if bits & 1 == 0 {
            self.release_pins();
        }
    }
    pub(super) fn release_pins(&mut self) {
        if let Some(p) = &mut self.output {
            p.held = GpioPending::new();
        }
    }
    pub(super) fn held(&self) -> GpioPending {
        self.output
            .as_ref()
            .map_or_else(GpioPending::new, |p| p.held)
    }

    #[inline]
    fn drive(
        &mut self,
        config: &SmConfig,
        pending: &mut GpioPending,
        dirs: bool,
        data: u32,
        out_bits: Option<u8>,
    ) {
        let control = self.output_control();
        if control & 1 != 0 {
            self.release_pins();
        }
        let (base, count) = if let Some(bits) = out_bits {
            if control & 2 != 0 && data & (1 << ((control >> 2) & 31)) == 0 {
                return;
            }
            (config.out_base, config.out_count.min(bits))
        } else {
            (config.set_base, config.set_count)
        };
        let write = if dirs {
            GpioPending::set_pindirs
        } else {
            GpioPending::set_pins
        };
        write(pending, base, count, data);
        if control & 1 != 0 {
            write(&mut self.output.as_mut().unwrap().held, base, count, data);
        }
    }

    pub fn new() -> Self {
        Self::default()
    }
}

/// Reason why a state machine is stalled.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StallReason {
    /// WAIT for GPIO/pin/IRQ condition not yet met.
    Wait,
    /// IRQ wait: flag was set, waiting for it to be cleared.
    /// The `u8` is the resolved IRQ number. On retry, the scheduler should
    /// check if the flag is cleared (without re-setting it).
    IrqWait(u8),
    /// PUSH blocked: RX FIFO full.
    PushFull,
    /// PULL blocked: TX FIFO empty.
    PullEmpty,
    /// Forced/EXEC'd IRQ SET WAIT: waiting for flag to be cleared.
    /// Like IrqWait, but does NOT advance PC on resume (forced instructions
    /// don't modify PC). The `u16` is the raw instruction for EXEC_STALLED.
    ExecIrqWait { raw: u16, irq_num: u8 },
    /// OUT EXEC or MOV EXEC: instruction to be executed next cycle.
    ExecStall(u16),
}

/// PIO state machine configuration (from SMx_* registers).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SmConfig {
    /// Side-set configuration.
    pub side_set: SideSetConfig,
    /// Side-set pindirs: if true, side-set affects pin directions instead of values.
    pub side_set_pindirs: bool,
    /// EXECCTRL: wrap_top (inclusive upper PC bound).
    pub wrap_top: u8,
    /// EXECCTRL: wrap_bottom (inclusive lower PC bound).
    pub wrap_bottom: u8,
    /// SHIFTCTRL: push threshold (0 = 32 bits).
    pub push_threshold: u8,
    /// SHIFTCTRL: pull threshold (0 = 32 bits).
    pub pull_threshold: u8,
    /// SHIFTCTRL: autopush enabled.
    pub autopush: bool,
    /// SHIFTCTRL: autopull enabled.
    pub autopull: bool,
    /// SHIFTCTRL: IN shift direction. true = shift right, false = shift left.
    pub in_shift_right: bool,
    /// SHIFTCTRL: OUT shift direction. true = shift right, false = shift left.
    pub out_shift_right: bool,
    /// PINCTRL: SET base pin.
    pub set_base: u8,
    /// PINCTRL: SET count (0-5).
    pub set_count: u8,
    /// PINCTRL: OUT base pin.
    pub out_base: u8,
    /// PINCTRL: OUT count (0-32).
    pub out_count: u8,
    /// PINCTRL: IN base pin.
    pub in_base: u8,
    /// PINCTRL: SIDESET base pin.
    pub sideset_base: u8,
    /// EXECCTRL: JMP PIN — GPIO number used for JMP PIN condition.
    pub jmp_pin: u8,
    /// EXECCTRL: STATUS_SEL (false = TX FIFO level < N, true = RX FIFO level < N).
    pub status_sel_rx: bool,
    /// EXECCTRL: STATUS_N (FIFO threshold or V1 IRQ index).
    pub status_n: u8,
}

impl Default for SmConfig {
    fn default() -> Self {
        Self {
            side_set: SideSetConfig::none(),
            side_set_pindirs: false,
            wrap_top: 31,
            wrap_bottom: 0,
            push_threshold: 32,
            pull_threshold: 32,
            autopush: false,
            autopull: false,
            in_shift_right: true,
            out_shift_right: true,
            set_base: 0,
            set_count: 1,
            out_base: 0,
            out_count: 0,
            in_base: 0,
            sideset_base: 0,
            jmp_pin: 0,
            status_sel_rx: false,
            status_n: 0,
        }
    }
}

impl SmConfig {
    pub fn new() -> Self {
        Self::default()
    }

    /// Effective push threshold (0 maps to 32).
    pub fn effective_push_threshold(&self) -> u8 {
        if self.push_threshold == 0 {
            32
        } else {
            self.push_threshold
        }
    }

    /// Effective pull threshold (0 maps to 32).
    pub fn effective_pull_threshold(&self) -> u8 {
        if self.pull_threshold == 0 {
            32
        } else {
            self.pull_threshold
        }
    }
}

/// PIO FIFO for one state machine.
///
/// Each SM has a 4-entry TX FIFO and 4-entry RX FIFO.
/// FIFOs can be joined to create a single 8-entry FIFO in one direction.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PioFifo {
    tx: [u32; 8],
    pub(super) rx: [u32; 8],
    tx_read: usize,
    tx_write: usize,
    tx_count: usize,
    rx_read: usize,
    rx_write: usize,
    rx_count: usize,
    /// TX depth (4 normally, 8 if joined TX).
    tx_depth: usize,
    /// RX depth (4 normally, 8 if joined RX).
    rx_depth: usize,
    /// FSTAT bits for this SM at bit positions 0, 8, 16, and 24.
    // Cache: FSTAT is derived from FIFO levels and configured depths.
    #[serde(skip)]
    status: u32,
}

impl Default for PioFifo {
    fn default() -> Self {
        Self {
            tx: [0; 8],
            rx: [0; 8],
            tx_read: 0,
            tx_write: 0,
            tx_count: 0,
            rx_read: 0,
            rx_write: 0,
            rx_count: 0,
            tx_depth: 4,
            rx_depth: 4,
            status: (1 << 8) | (1 << 24),
        }
    }
}

impl PioFifo {
    /// Recompute the FIFO status bits after restoring levels and geometry.
    pub fn restore_caches(&mut self) {
        self.refresh_status();
    }

    /// Reject indices and depths that would make a later FIFO access panic.
    pub fn valid_saved_state(&self) -> bool {
        matches!(
            (self.tx_depth, self.rx_depth),
            (0, 0) | (4, 4) | (8, 0) | (0, 8)
        ) && self.valid_indices()
    }
    pub(super) fn valid_indices(&self) -> bool {
        self.tx_read < self.tx_depth.max(1)
            && self.tx_write < self.tx_depth.max(1)
            && self.rx_read < self.rx_depth.max(1)
            && self.rx_write < self.rx_depth.max(1)
            && self.tx_count <= self.tx_depth
            && self.rx_count <= self.rx_depth
    }

    #[inline]
    fn recompute_status(&self) -> u32 {
        u32::from(self.rx_count >= self.rx_depth)
            | (u32::from(self.rx_count == 0) << 8)
            | (u32::from(self.tx_count >= self.tx_depth) << 16)
            | (u32::from(self.tx_count == 0) << 24)
    }

    #[inline]
    fn refresh_status(&mut self) {
        self.status = self.recompute_status();
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Configure FIFO join mode.
    /// join_tx: join both FIFOs for TX (8-entry TX, no RX).
    /// join_rx: join both FIFOs for RX (8-entry RX, no TX).
    /// Both false: normal mode (4+4). Both true: disable both FIFOs.
    pub fn set_join(&mut self, join_tx: bool, join_rx: bool) {
        let (new_tx_depth, new_rx_depth) = if join_tx && join_rx {
            (0, 0)
        } else if join_tx {
            (8, 0)
        } else if join_rx {
            (0, 8)
        } else {
            (4, 4)
        };
        // Only flush FIFOs when the join mode actually changes.
        // RP2040 flushes on join transition, not on every SHIFTCTRL write.
        if new_tx_depth != self.tx_depth || new_rx_depth != self.rx_depth {
            self.tx_depth = new_tx_depth;
            self.rx_depth = new_rx_depth;
            self.tx_read = 0;
            self.tx_write = 0;
            self.tx_count = 0;
            self.rx_read = 0;
            self.rx_write = 0;
            self.rx_count = 0;
            self.refresh_status();
        }
    }

    pub fn tx_push(&mut self, value: u32) -> bool {
        if self.tx_count >= self.tx_depth {
            return false; // Full
        }
        self.tx[self.tx_write] = value;
        self.tx_write = (self.tx_write + 1) % self.tx_depth.max(1);
        self.tx_count += 1;
        self.refresh_status();
        true
    }

    pub fn tx_pop(&mut self) -> Option<u32> {
        if self.tx_count == 0 {
            return None;
        }
        let val = self.tx[self.tx_read];
        self.tx_read = (self.tx_read + 1) % self.tx_depth.max(1);
        self.tx_count -= 1;
        self.refresh_status();
        Some(val)
    }

    pub fn rx_push(&mut self, value: u32) -> bool {
        if self.rx_count >= self.rx_depth {
            return false; // Full
        }
        self.rx[self.rx_write] = value;
        self.rx_write = (self.rx_write + 1) % self.rx_depth.max(1);
        self.rx_count += 1;
        self.refresh_status();
        true
    }

    pub fn rx_pop(&mut self) -> Option<u32> {
        if self.rx_count == 0 {
            return None;
        }
        let val = self.rx[self.rx_read];
        self.rx_read = (self.rx_read + 1) % self.rx_depth.max(1);
        self.rx_count -= 1;
        self.refresh_status();
        Some(val)
    }

    pub fn tx_full(&self) -> bool {
        self.tx_count >= self.tx_depth
    }

    pub fn tx_empty(&self) -> bool {
        self.tx_count == 0
    }

    pub fn rx_full(&self) -> bool {
        self.rx_count >= self.rx_depth
    }

    pub fn rx_empty(&self) -> bool {
        self.rx_count == 0
    }

    pub fn tx_level(&self) -> usize {
        self.tx_count
    }

    pub fn rx_level(&self) -> usize {
        self.rx_count
    }

    #[inline]
    pub(crate) fn status_bits(&self) -> u32 {
        debug_assert_eq!(self.status, self.recompute_status());
        self.status
    }

    #[inline]
    pub(crate) fn level_bits(&self) -> u32 {
        (self.tx_count as u32 & 0xf) | ((self.rx_count as u32 & 0xf) << 4)
    }

    /// Peek at the front of the RX FIFO without popping.
    pub fn rx_peek(&self) -> Option<u32> {
        if self.rx_count == 0 {
            None
        } else {
            Some(self.rx[self.rx_read])
        }
    }

    /// Configured TX depth (4 or 8 when joined).
    pub fn tx_depth_config(&self) -> usize {
        self.tx_depth
    }

    /// Configured RX depth (4 or 8 when joined).
    pub fn rx_depth_config(&self) -> usize {
        self.rx_depth
    }

    pub(super) fn reset_depths(&mut self, tx: usize, rx: usize) {
        self.tx_depth = tx;
        self.rx_depth = rx;
        self.clear();
    }
    pub fn clear(&mut self) {
        self.tx_read = 0;
        self.tx_write = 0;
        self.tx_count = 0;
        self.rx_read = 0;
        self.rx_write = 0;
        self.rx_count = 0;
        self.refresh_status();
    }
}

/// Pending GPIO output changes from instruction execution.
///
/// Accumulated during execution, committed atomically by the PIO block
/// after all SMs at the same tick have been stepped.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct GpioPending {
    /// Pins to set (value).
    pub pin_values: u32,
    /// Mask of pins whose value is being set.
    pub pin_mask: u32,
    /// Pin directions to set.
    pub pindir_values: u32,
    /// Mask of pins whose direction is being set.
    pub pindir_mask: u32,
}

impl GpioPending {
    #[inline]
    pub fn new() -> Self {
        Self {
            pin_values: 0,
            pin_mask: 0,
            pindir_values: 0,
            pindir_mask: 0,
        }
    }

    /// Set a range of pins starting at `base` with `count` bits from `value`.
    /// Pins wrap at 32 (GPIO0-31 address space; only 0-29 exist on RP2040).
    #[inline]
    pub fn set_pins(&mut self, base: u8, count: u8, value: u32) {
        let mask = pin_mask(base, count);
        let shifted = scatter_bits(value, base, count);
        self.pin_values = (self.pin_values & !mask) | shifted;
        self.pin_mask |= mask;
    }

    /// Set a range of pin directions starting at `base` with `count` bits from `value`.
    pub fn set_pindirs(&mut self, base: u8, count: u8, value: u32) {
        let mask = pin_mask(base, count);
        let shifted = scatter_bits(value, base, count);
        self.pindir_values = (self.pindir_values & !mask) | shifted;
        self.pindir_mask |= mask;
    }
}

/// Build a bitmask for `count` pins starting at `base`, wrapping at bit 31.
///
/// RP2040 PIO uses 32-bit pin space (0-31). Only GPIO 0-29 physically exist,
/// but the PIO hardware wraps at 32 regardless.
#[inline(always)]
pub(super) fn pin_mask(base: u8, count: u8) -> u32 {
    if count == 0 {
        return 0;
    }
    if count >= 32 {
        return u32::MAX;
    }
    let mask = (1u32 << count) - 1;
    // Rotate mask to start at `base`, wrapping at bit 31
    mask.rotate_left(base as u32)
}

/// Scatter the low `count` bits of `value` into positions starting at `base`,
/// wrapping at bit 31. Handles the case where base + count > 32.
#[inline]
pub(super) fn scatter_bits(value: u32, base: u8, count: u8) -> u32 {
    if count == 0 {
        return 0;
    }
    let mask = if count >= 32 {
        u32::MAX
    } else {
        (1u32 << count) - 1
    };
    let masked = value & mask;
    masked.rotate_left(base as u32)
}

/// Read `count` GPIO input pins starting at `base` into the low bits.
/// Uses 32-bit pin space with wrap at bit 31.
fn read_pins(gpio_in: u32, base: u8, count: u8) -> u32 {
    if count == 0 {
        return 0;
    }
    // Rotate input so base pin is at bit 0
    let rotated = gpio_in.rotate_right((base & 0x1F) as u32);
    let mask = if count >= 32 {
        u32::MAX
    } else {
        (1u32 << count) - 1
    };
    rotated & mask
}

/// Resolve a relative IRQ number.
///
/// RP2040 spec: "The state machine index is added to the 2 LSBs of the IRQ number,
/// by way of modulo-4 addition on those two bits." Bit 2 is preserved.
fn resolve_irq_relative(index: u8, sm_index: u8) -> u8 {
    let low2 = (index & 0x03).wrapping_add(sm_index) & 0x03;
    (index & 0x04) | low2
}

/// Result of executing one instruction.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExecResult {
    /// Instruction executed normally. PC should advance (or was set by JMP/MOV PC/OUT PC).
    Ok,
    /// Instruction executed but data was dropped (non-blocking PUSH to full RX FIFO,
    /// or IN with autopush when RX FIFO is full). Caller should set FDEBUG.RXSTALL.
    OkRxDrop,
    /// Instruction stalled. SM should not advance PC.
    Stall(StallReason),
}

// ---------------------------------------------------------------------------
// Instruction execution
// ---------------------------------------------------------------------------

/// Execute a single decoded PIO instruction on the given state machine.
///
/// This is a pure state-machine transformation — no scheduling, no clock dividers.
/// The caller (PIO block) handles delay cycles, side-set pin commit, and scheduling.
///
/// `gpio_in`: current resolved GPIO input state (for IN PINS, WAIT GPIO/PIN, JMP PIN).
/// `sm_index`: this SM's index (0-3), used for IRQ relative flag.
///
/// **PC contract**: On `ExecResult::Ok`, the PC has already been advanced internally
/// (including wrap handling). On `ExecResult::Stall`, PC is unchanged and the caller
/// should retry the same instruction on the next eligible tick.
/// The caller should apply `delay` cycles from the instruction after successful execution.
#[inline]
pub fn execute_instruction<P: super::irq::IrqPort>(
    sm: &mut SmState,
    config: &SmConfig,
    instr: &PioInstruction,
    fifo: &mut PioFifo,
    irq_flags: &mut P,
    gpio_pending: &mut GpioPending,
    gpio_in: u32,
    sm_index: u8,
) -> ExecResult {
    match &instr.opcode {
        Opcode::RxMove { get, index } => {
            let i = usize::from(index.unwrap_or(sm.y as u8) & 3);
            let mode = irq_flags.config();
            if *get && mode.get {
                sm.osr = fifo.rx[i];
                sm.osr_shift_count = 0;
            } else if !*get && mode.put {
                fifo.rx[i] = sm.isr;
            }
            advance_pc(sm, config);
            ExecResult::Ok
        }
        Opcode::Jmp { condition, address } => exec_jmp(sm, config, *condition, *address, gpio_in),
        Opcode::Wait {
            polarity,
            source,
            index,
            relative,
        } => exec_wait(
            sm, config, *polarity, *source, *index, *relative, irq_flags, gpio_in, sm_index,
        ),
        Opcode::In { source, bit_count } => exec_in(
            sm,
            config,
            fifo,
            *source,
            *bit_count,
            irq_flags.input(gpio_in, config.in_base),
        ),
        Opcode::Out {
            destination,
            bit_count,
        } => exec_out(sm, config, fifo, gpio_pending, *destination, *bit_count),
        Opcode::Push { if_full, block } => exec_push(sm, config, fifo, *if_full, *block),
        Opcode::Pull { if_empty, block } => exec_pull(sm, config, fifo, *if_empty, *block),
        Opcode::Mov {
            destination,
            op,
            source,
        } => {
            exec_mov(
                irq_flags,
                sm,
                config,
                fifo,
                gpio_pending,
                *destination,
                *op,
                *source,
                gpio_in,
            );
            ExecResult::Ok
        }
        Opcode::Irq {
            clear,
            wait,
            relative,
            index,
        } => exec_irq(
            sm, config, irq_flags, *clear, *wait, *relative, *index, sm_index,
        ),
        Opcode::Set { destination, data } => {
            exec_set(sm, gpio_pending, config, *destination, *data)
        }
    }
}

/// Execute a forced instruction (SM_INSTR register write).
/// Works even when SM is disabled. Does not affect delay or side-set.
/// Execute a forced instruction (SM_INSTR register write).
///
/// Per RP2040 datasheet: forced and EXEC'd instructions do NOT advance the
/// program counter. The PC is saved before execution and restored after,
/// unless the instruction itself explicitly sets PC (JMP, MOV PC, OUT PC).
/// Delay and side-set from the instruction word are ignored.
///
/// If the forced instruction stalls, it is latched internally and retried
/// until completion. The caller (C3 block scheduler) must handle this via
/// `SmState::stall`.
pub fn exec_forced<P: super::irq::IrqPort>(
    sm: &mut SmState,
    config: &SmConfig,
    raw_instr: u16,
    fifo: &mut PioFifo,
    irq_flags: &mut P,
    gpio_pending: &mut GpioPending,
    gpio_in: u32,
    sm_index: u8,
) -> ExecResult {
    // Decode with the SM's side-set config, but ignore delay/side-set
    let decoded = match if P::V1 {
        decode_v1(raw_instr, config.side_set)
    } else {
        decode(raw_instr, config.side_set)
    } {
        Some(d) => d,
        None => return ExecResult::Ok, // Invalid instruction: NOP
    };

    // Forced instructions don't advance PC. We save PC before execution and
    // always restore it, EXCEPT when the instruction explicitly writes to PC:
    // - JMP (taken): PC = target address
    // - MOV to PC: PC = source value
    // - OUT to PC: PC = shifted data
    //
    // For JMP, we can't distinguish "taken to address X" from "not taken,
    // advance_pc happened to land on X" by comparing PC values alone. So we
    // always restore PC for JMP and then re-apply the taken target if the JMP
    // condition was met. We detect this by re-evaluating the condition.
    // However, JMP X-- and Y-- have side effects (decrement) that already
    // happened, so we check the *pre-decrement* result stored in the PC.
    //
    // Simpler correct approach: save PC, execute (which may advance_pc or
    // set PC explicitly), then always restore. For MOV PC and OUT PC, we know
    // the instruction intended to write PC, so we re-set it. For JMP, we check
    // if PC moved to the target address (taken) vs elsewhere (not taken + advance).
    let saved_pc = sm.pc;
    let result = execute_instruction(
        sm,
        config,
        &decoded,
        fifo,
        irq_flags,
        gpio_pending,
        gpio_in,
        sm_index,
    );
    let post_pc = sm.pc;

    // Always restore PC first
    sm.pc = saved_pc;

    // Then re-apply explicit PC writes
    match &decoded.opcode {
        Opcode::Jmp { address, .. } => {
            // JMP always modifies PC: either to target (taken) or via advance_pc (not taken).
            // If post_pc == address, the JMP was taken → keep target.
            // If post_pc != address, the JMP fell through → keep saved_pc (already restored).
            if post_pc == *address {
                sm.pc = post_pc;
            }
        }
        Opcode::Mov {
            destination: MovDestination::Pc,
            ..
        }
        | Opcode::Out {
            destination: OutDestination::Pc,
            ..
        } => {
            // These always write to PC explicitly → keep the written value
            sm.pc = post_pc;
        }
        _ => {
            // All other instructions: PC already restored to saved_pc
        }
    }

    result
}

// ---------------------------------------------------------------------------
// Individual instruction implementations
// ---------------------------------------------------------------------------

#[inline]
fn exec_jmp(
    sm: &mut SmState,
    config: &SmConfig,
    condition: JmpCondition,
    address: u8,
    gpio_in: u32,
) -> ExecResult {
    let take = match condition {
        JmpCondition::Always => true,
        JmpCondition::NotX => sm.x == 0,
        JmpCondition::XDec => {
            let result = sm.x != 0;
            sm.x = sm.x.wrapping_sub(1);
            result
        }
        JmpCondition::NotY => sm.y == 0,
        JmpCondition::YDec => {
            let result = sm.y != 0;
            sm.y = sm.y.wrapping_sub(1);
            result
        }
        JmpCondition::XNeY => sm.x != sm.y,
        JmpCondition::Pin => {
            // Test the GPIO selected by JMP_PIN
            (gpio_in >> config.jmp_pin) & 1 != 0
        }
        JmpCondition::NotOsre => {
            // OSR is not empty (shift count < threshold)
            sm.osr_shift_count < config.effective_pull_threshold()
        }
    };

    if take {
        sm.pc = address & 0x1F;
    } else {
        advance_pc(sm, config);
    }
    ExecResult::Ok
}

fn exec_wait<P: super::irq::IrqPort>(
    sm: &mut SmState,
    config: &SmConfig,
    polarity: bool,
    source: WaitSource,
    index: u8,
    relative: bool,
    irq_flags: &mut P,
    gpio_in: u32,
    sm_index: u8,
) -> ExecResult {
    let condition_met = match source {
        WaitSource::Gpio => {
            // Absolute GPIO number (0-31, not mapped)
            let pin = index & 0x1F;
            let level = (gpio_in >> pin) & 1 != 0;
            level == polarity
        }
        WaitSource::JmpPin => ((gpio_in >> ((config.jmp_pin + index) & 31)) & 1 != 0) == polarity,
        WaitSource::Pin => {
            let gpio_in = irq_flags.input(gpio_in, config.in_base);
            // Mapped through IN_BASE: pin = (IN_BASE + index) % 32
            let pin = (config.in_base.wrapping_add(index)) & 0x1F;
            let level = (gpio_in >> pin) & 1 != 0;
            level == polarity
        }
        WaitSource::Irq => {
            let irq_num = if relative {
                resolve_irq_relative(index, sm_index)
            } else if P::V1 {
                index
            } else {
                index & 7
            };
            let flag = irq_flags.raised(irq_num);
            if flag && polarity {
                // WAIT 1 IRQ: clear the flag when condition is met
                irq_flags.clear(irq_num);
                true
            } else {
                !flag && !polarity
            }
        }
    };

    if condition_met {
        advance_pc(sm, config);
        ExecResult::Ok
    } else {
        ExecResult::Stall(StallReason::Wait)
    }
}

fn exec_in(
    sm: &mut SmState,
    config: &SmConfig,
    fifo: &mut PioFifo,
    source: InSource,
    bit_count: u8,
    gpio_in: u32,
) -> ExecResult {
    let bits = bit_count.min(32);

    // Autopush pre-check: if the shift would trigger an autopush AND the FIFO
    // is full, stall BEFORE shifting. This prevents data corruption on retry —
    // without this, the same bits would be shifted into ISR twice.
    if config.autopush {
        let new_count = (sm.isr_shift_count + bits).min(32);
        if new_count >= config.effective_push_threshold() && fifo.rx_full() {
            return ExecResult::Stall(StallReason::PushFull);
        }
    }

    let data = match source {
        InSource::Pins => read_pins(gpio_in, config.in_base, bits),
        InSource::X => sm.x,
        InSource::Y => sm.y,
        InSource::Null => 0,
        InSource::Isr => sm.isr,
        InSource::Osr => sm.osr,
    };

    // Mask to bit_count bits
    let mask = if bits >= 32 {
        u32::MAX
    } else {
        (1u32 << bits) - 1
    };
    let data = data & mask;

    // Shift data into ISR (handle 32-bit shift without overflow)
    if config.in_shift_right {
        sm.isr = if bits >= 32 { 0 } else { sm.isr >> bits };
        sm.isr |= if bits >= 32 {
            data
        } else {
            data << (32 - bits)
        };
    } else {
        sm.isr = if bits >= 32 { 0 } else { sm.isr << bits };
        sm.isr |= data;
    }
    sm.isr_shift_count = (sm.isr_shift_count + bits).min(32);

    // Autopush: threshold reached, push ISR to RX FIFO and reset
    // (FIFO space was already verified in the pre-check above)
    if config.autopush && sm.isr_shift_count >= config.effective_push_threshold() {
        fifo.rx_push(sm.isr);
        sm.isr = 0;
        sm.isr_shift_count = 0;
    }

    advance_pc(sm, config);
    ExecResult::Ok
}

fn exec_out(
    sm: &mut SmState,
    config: &SmConfig,
    fifo: &mut PioFifo,
    gpio_pending: &mut GpioPending,
    destination: OutDestination,
    bit_count: u8,
) -> ExecResult {
    // Autopull: if OSR is empty (shift count >= threshold), auto-pull before shift
    if config.autopull && sm.osr_shift_count >= config.effective_pull_threshold() {
        match fifo.tx_pop() {
            Some(val) => {
                sm.osr = val;
                sm.osr_shift_count = 0;
                sm.osr_loaded = true;
            }
            None => {
                return ExecResult::Stall(StallReason::PullEmpty);
            }
        }
    }

    shift_out(sm, config, gpio_pending, destination, bit_count)
}

#[inline]
pub(super) fn shift_out(
    sm: &mut SmState,
    config: &SmConfig,
    gpio_pending: &mut GpioPending,
    destination: OutDestination,
    bit_count: u8,
) -> ExecResult {
    let bits = bit_count.min(32);
    let mask = if bits >= 32 {
        u32::MAX
    } else {
        (1u32 << bits) - 1
    };

    // Shift data out of OSR (handle 32-bit shift without overflow)
    let data = if config.out_shift_right {
        let val = sm.osr & mask;
        sm.osr = if bits >= 32 { 0 } else { sm.osr >> bits };
        val
    } else {
        let val = if bits >= 32 {
            sm.osr
        } else {
            (sm.osr >> (32 - bits)) & mask
        };
        sm.osr = if bits >= 32 { 0 } else { sm.osr << bits };
        val
    };
    sm.osr_shift_count = (sm.osr_shift_count + bits).min(32);

    // Write to destination
    match destination {
        OutDestination::Pins => {
            sm.drive(config, gpio_pending, false, data, Some(bits));
        }
        OutDestination::X => sm.x = data,
        OutDestination::Y => sm.y = data,
        OutDestination::Null => {} // discard
        OutDestination::Pindirs => {
            sm.drive(config, gpio_pending, true, data, Some(bits));
        }
        OutDestination::Pc => {
            sm.pc = (data & 0x1F) as u8;
            return ExecResult::Ok; // Don't advance PC
        }
        OutDestination::Isr => {
            sm.isr = data;
            sm.isr_shift_count = bits;
        }
        OutDestination::Exec => {
            // Execute `data` as an instruction on next cycle
            sm.stall = Some(StallReason::ExecStall(data as u16));
            advance_pc(sm, config);
            return ExecResult::Ok;
        }
    }

    advance_pc(sm, config);
    ExecResult::Ok
}

fn exec_push(
    sm: &mut SmState,
    config: &SmConfig,
    fifo: &mut PioFifo,
    if_full: bool,
    block: bool,
) -> ExecResult {
    // if_full: only push if ISR shift count >= push threshold
    let should_push = if if_full {
        sm.isr_shift_count >= config.effective_push_threshold()
    } else {
        true
    };

    if !should_push {
        advance_pc(sm, config);
        return ExecResult::Ok;
    }

    if fifo.rx_full() {
        if block {
            return ExecResult::Stall(StallReason::PushFull);
        }
        // Non-blocking: discard and continue. Caller sets FDEBUG.RXSTALL.
        advance_pc(sm, config);
        return ExecResult::OkRxDrop;
    }

    fifo.rx_push(sm.isr);
    sm.isr = 0;
    sm.isr_shift_count = 0;
    advance_pc(sm, config);
    ExecResult::Ok
}

fn exec_pull(
    sm: &mut SmState,
    config: &SmConfig,
    fifo: &mut PioFifo,
    if_empty: bool,
    block: bool,
) -> ExecResult {
    // if_empty: only pull if OSR shift count >= pull threshold
    let should_pull = if if_empty {
        sm.osr_shift_count >= config.effective_pull_threshold()
    } else {
        true
    };

    if !should_pull {
        advance_pc(sm, config);
        return ExecResult::Ok;
    }

    match fifo.tx_pop() {
        Some(val) => {
            sm.osr = val;
            sm.osr_shift_count = 0;
            sm.osr_loaded = true;
        }
        None => {
            if block {
                return ExecResult::Stall(StallReason::PullEmpty);
            }
            // Non-blocking: copy X to OSR
            sm.osr = sm.x;
            sm.osr_shift_count = 0;
        }
    }

    advance_pc(sm, config);
    ExecResult::Ok
}

// Keeps its register use out of the dispatcher that every instruction passes.
#[inline(never)]
fn exec_mov<P: super::irq::IrqPort>(
    irq_flags: &P,
    sm: &mut SmState,
    config: &SmConfig,
    fifo: &mut PioFifo,
    gpio_pending: &mut GpioPending,
    destination: MovDestination,
    op: MovOp,
    source: MovSource,
    gpio_in: u32,
) {
    // Read source
    let raw = match source {
        MovSource::Pins => read_pins(irq_flags.input(gpio_in, config.in_base), config.in_base, 32),
        MovSource::X => sm.x,
        MovSource::Y => sm.y,
        MovSource::Null => 0,
        MovSource::Status if irq_flags.config().status_irq => {
            0u32.wrapping_sub(irq_flags.raised(config.status_n) as u32)
        }
        MovSource::Status => {
            // MOV STATUS: TX/RX FIFO level comparison
            let level = if config.status_sel_rx {
                fifo.rx_level()
            } else {
                fifo.tx_level()
            };
            if level < config.status_n as usize {
                u32::MAX
            } else {
                0
            }
        }
        MovSource::Isr => sm.isr,
        MovSource::Osr => sm.osr,
    };

    // Apply operation
    let value = match op {
        MovOp::None => raw,
        MovOp::Invert => !raw,
        MovOp::BitReverse => raw.reverse_bits(),
    };

    // Write destination
    match destination {
        MovDestination::PinDirs => {
            gpio_pending.set_pindirs(config.out_base, config.out_count, value)
        }
        MovDestination::Pins => {
            gpio_pending.set_pins(config.out_base, config.out_count, value);
        }
        MovDestination::X => sm.x = value,
        MovDestination::Y => sm.y = value,
        MovDestination::Exec => {
            sm.stall = Some(StallReason::ExecStall(value as u16));
            advance_pc(sm, config);
            return;
        }
        MovDestination::Pc => {
            sm.pc = (value & 0x1F) as u8;
            return; // Don't advance PC
        }
        MovDestination::Isr => {
            sm.isr = value;
            sm.isr_shift_count = 0;
        }
        MovDestination::Osr => {
            sm.osr = value;
            sm.osr_shift_count = 0;
        }
    }

    advance_pc(sm, config);
}

fn exec_irq<P: super::irq::IrqPort>(
    sm: &mut SmState,
    config: &SmConfig,
    irq_flags: &mut P,
    clear: bool,
    wait: bool,
    relative: bool,
    index: u8,
    sm_index: u8,
) -> ExecResult {
    let irq_num = if relative {
        resolve_irq_relative(index, sm_index)
    } else if P::V1 {
        index
    } else {
        index & 7
    };

    if clear {
        // Clear the IRQ flag
        irq_flags.clear(irq_num);
    } else {
        // Set the IRQ flag
        irq_flags.set(irq_num);
        if wait {
            // Wait for the flag to be cleared (by another SM or CPU)
            // Since we just set it, it's not cleared yet → stall.
            // NOTE: The scheduler must detect that this is an IRQ-wait stall
            // and NOT re-execute the instruction from scratch. On retry, it
            // should only check if the flag has been cleared (not re-set it).
            // This is handled via SmState::stall = Some(StallReason::IrqWait(irq_num)).
            sm.stall = Some(StallReason::IrqWait(irq_num));
            return ExecResult::Stall(StallReason::IrqWait(irq_num));
        }
    }

    advance_pc(sm, config);
    ExecResult::Ok
}

#[inline]
fn exec_set(
    sm: &mut SmState,
    gpio_pending: &mut GpioPending,
    config: &SmConfig,
    destination: SetDestination,
    data: u8,
) -> ExecResult {
    let value = data as u32;
    match destination {
        SetDestination::Pins => {
            sm.drive(config, gpio_pending, false, value, None);
        }
        SetDestination::X => sm.x = value,
        SetDestination::Y => sm.y = value,
        SetDestination::Pindirs => {
            sm.drive(config, gpio_pending, true, value, None);
        }
    }

    advance_pc(sm, config);
    ExecResult::Ok
}

/// Advance PC with wrap support.
#[inline(always)]
pub fn advance_pc(sm: &mut SmState, config: &SmConfig) {
    if sm.pc == config.wrap_top {
        sm.pc = config.wrap_bottom;
    } else {
        sm.pc = (sm.pc + 1) & 0x1F;
    }
}

// ---------------------------------------------------------------------------
// Side-set application (called by PIO block after instruction execution)
// ---------------------------------------------------------------------------

/// Apply side-set pin outputs from a decoded instruction.
///
/// Called by the PIO block scheduler, not by execute_instruction itself,
/// because side-set happens even when the instruction stalls.
pub fn apply_side_set(config: &SmConfig, instr: &PioInstruction, gpio_pending: &mut GpioPending) {
    if let Some(ss_value) = instr.side_set {
        if config.side_set_pindirs {
            gpio_pending.set_pindirs(config.sideset_base, config.side_set.count, ss_value as u32);
        } else {
            gpio_pending.set_pins(config.sideset_base, config.side_set.count, ss_value as u32);
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

impl mimop::state::RestoreState for PioFifo {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "PioFifo state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    // Helper: create a default SM + config for testing
    fn test_sm() -> SmState {
        SmState::new()
    }

    fn test_config() -> SmConfig {
        SmConfig::new()
    }

    fn exec(
        sm: &mut SmState,
        config: &SmConfig,
        instr: &PioInstruction,
        fifo: &mut PioFifo,
        irq_flags: &mut u8,
        gpio_pending: &mut GpioPending,
        gpio_in: u32,
    ) -> ExecResult {
        execute_instruction(sm, config, instr, fifo, irq_flags, gpio_pending, gpio_in, 0)
    }

    fn make_instr(opcode: Opcode) -> PioInstruction {
        PioInstruction {
            opcode,
            delay: 0,
            side_set: None,
        }
    }

    #[allow(dead_code)]
    fn make_instr_delay(opcode: Opcode, delay: u8) -> PioInstruction {
        PioInstruction {
            opcode,
            delay,
            side_set: None,
        }
    }

    // =====================================================================
    // FIFO tests
    // =====================================================================

    #[test]
    fn fifo_basic_push_pop() {
        let mut fifo = PioFifo::new();
        assert!(fifo.tx_empty());
        assert!(!fifo.tx_full());

        assert!(fifo.tx_push(0xDEAD));
        assert!(fifo.tx_push(0xBEEF));
        assert_eq!(fifo.tx_level(), 2);

        assert_eq!(fifo.tx_pop(), Some(0xDEAD));
        assert_eq!(fifo.tx_pop(), Some(0xBEEF));
        assert_eq!(fifo.tx_pop(), None);
        assert!(fifo.tx_empty());
    }

    #[test]
    fn fifo_depth_4_overflow() {
        let mut fifo = PioFifo::new();
        for i in 0..4 {
            assert!(fifo.tx_push(i));
        }
        assert!(fifo.tx_full());
        assert!(!fifo.tx_push(99)); // should fail
        assert_eq!(fifo.tx_level(), 4);
    }

    #[test]
    fn fifo_join_tx_depth_8() {
        let mut fifo = PioFifo::new();
        fifo.set_join(true, false);
        for i in 0..8 {
            assert!(fifo.tx_push(i));
        }
        assert!(fifo.tx_full());
        assert!(!fifo.tx_push(99));

        for i in 0..8 {
            assert_eq!(fifo.tx_pop(), Some(i));
        }
    }

    #[test]
    fn fifo_join_rx_depth_8() {
        let mut fifo = PioFifo::new();
        fifo.set_join(false, true);
        for i in 0..8 {
            assert!(fifo.rx_push(i));
        }
        assert!(fifo.rx_full());
        assert!(!fifo.rx_push(99));

        for i in 0..8 {
            assert_eq!(fifo.rx_pop(), Some(i));
        }
    }

    #[test]
    fn fifo_joined_flevel_reports_eight() {
        let mut tx = PioFifo::new();
        tx.set_join(true, false);
        for i in 0..8 {
            assert!(tx.tx_push(i));
        }
        assert_eq!(tx.level_bits(), 0x08);

        let mut rx = PioFifo::new();
        rx.set_join(false, true);
        for i in 0..8 {
            assert!(rx.rx_push(i));
        }
        assert_eq!(rx.level_bits(), 0x80);
    }

    #[test]
    fn fifo_cached_status_tracks_random_operations() {
        let mut fifo = PioFifo::new();
        let mut seed = 0x1234_5678u32;
        for _ in 0..20_000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            match seed % 10 {
                0 => {
                    fifo.tx_push(seed);
                }
                1 => {
                    fifo.tx_pop();
                }
                2 => {
                    fifo.rx_push(seed);
                }
                3 => {
                    fifo.rx_pop();
                }
                4 => fifo.clear(),
                5 => fifo.set_join(true, false),
                6 => fifo.set_join(false, true),
                7 => fifo.set_join(false, false),
                8 => fifo.set_join(true, true),
                _ => {
                    fifo.tx_push(seed);
                    fifo.rx_pop();
                }
            }
            assert_eq!(fifo.status_bits(), fifo.recompute_status());
        }
    }

    // =====================================================================
    // JMP tests
    // =====================================================================

    #[test]
    fn jmp_always() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::Always,
            address: 10,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.pc, 10);
    }

    #[test]
    fn jmp_not_x_taken() {
        let mut sm = test_sm();
        sm.x = 0; // X == 0, condition met
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::NotX,
            address: 5,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 5);
    }

    #[test]
    fn jmp_not_x_not_taken() {
        let mut sm = test_sm();
        sm.x = 42; // X != 0, condition not met
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::NotX,
            address: 5,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 1); // advanced past instruction at PC=0
    }

    #[test]
    fn jmp_x_dec_nonzero() {
        let mut sm = test_sm();
        sm.x = 3;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::XDec,
            address: 7,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 7); // taken because X was nonzero
        assert_eq!(sm.x, 2); // decremented
    }

    #[test]
    fn jmp_x_dec_zero() {
        let mut sm = test_sm();
        sm.x = 0;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::XDec,
            address: 7,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 1); // not taken because X was 0
        assert_eq!(sm.x, u32::MAX); // wrapping decrement
    }

    #[test]
    fn jmp_x_ne_y() {
        let mut sm = test_sm();
        sm.x = 10;
        sm.y = 20;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::XNeY,
            address: 3,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 3); // taken: X != Y

        sm.pc = 0;
        sm.y = 10; // now X == Y
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 1); // not taken
    }

    #[test]
    fn jmp_pin() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.jmp_pin = 5;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::Pin,
            address: 15,
        });

        // GPIO pin 5 high
        exec(
            &mut sm,
            &config,
            &instr,
            &mut fifo,
            &mut irq,
            &mut gpio,
            1 << 5,
        );
        assert_eq!(sm.pc, 15);

        // GPIO pin 5 low
        sm.pc = 0;
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 1);
    }

    #[test]
    fn jmp_not_osre() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.pull_threshold = 8;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::NotOsre,
            address: 20,
        });

        // OSR shift count = 0 < threshold 8 → not empty → jump taken
        sm.osr_shift_count = 0;
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 20);

        // OSR shift count = 8 >= threshold 8 → empty → not taken
        sm.pc = 0;
        sm.osr_shift_count = 8;
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 1);
    }

    // =====================================================================
    // WAIT tests
    // =====================================================================

    #[test]
    fn wait_gpio_high_met() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Wait {
            polarity: true,
            source: WaitSource::Gpio,
            index: 3,
            relative: false,
        });
        let result = exec(
            &mut sm,
            &config,
            &instr,
            &mut fifo,
            &mut irq,
            &mut gpio,
            1 << 3,
        );
        assert_eq!(result, ExecResult::Ok);
    }

    #[test]
    fn wait_gpio_high_not_met() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Wait {
            polarity: true,
            source: WaitSource::Gpio,
            index: 3,
            relative: false,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::Wait));
    }

    #[test]
    fn wait_irq_clears_flag() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0b0100u8; // IRQ 2 set
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Wait {
            polarity: true,
            source: WaitSource::Irq,
            index: 2,
            relative: false,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(irq & 0b0100, 0); // IRQ 2 cleared
    }

    #[test]
    fn wait_irq_relative() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // SM index 2, wait IRQ 1 REL → actual IRQ = (1+2)%8 = 3
        let instr = make_instr(Opcode::Wait {
            polarity: true,
            source: WaitSource::Irq,
            index: 1,
            relative: true,
        });
        // IRQ 3 not set → stall
        let result = execute_instruction(
            &mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0, 2,
        );
        assert_eq!(result, ExecResult::Stall(StallReason::Wait));

        // Set IRQ 3
        irq = 1 << 3;
        let result = execute_instruction(
            &mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0, 2,
        );
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(irq & (1 << 3), 0); // cleared
    }

    // =====================================================================
    // SET tests
    // =====================================================================

    #[test]
    fn set_pins() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.set_base = 2;
        config.set_count = 3;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Set {
            destination: SetDestination::Pins,
            data: 0b101,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        // Pins 2,3,4 with value 101 → pin2=1, pin3=0, pin4=1
        assert_eq!(gpio.pin_mask & 0b11100, 0b11100); // pins 2-4
        assert_eq!(gpio.pin_values & 0b11100, 0b10100); // 101 << 2
    }

    #[test]
    fn set_x() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Set {
            destination: SetDestination::X,
            data: 31,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.x, 31);
    }

    #[test]
    fn set_pindirs() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.set_base = 0;
        config.set_count = 2;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Set {
            destination: SetDestination::Pindirs,
            data: 0b11,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(gpio.pindir_mask & 0b11, 0b11);
        assert_eq!(gpio.pindir_values & 0b11, 0b11);
    }

    // =====================================================================
    // IN tests
    // =====================================================================

    #[test]
    fn in_null_shift_right() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.in_shift_right = true;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // IN NULL 8: shifts 8 zero bits into ISR from the left
        let instr = make_instr(Opcode::In {
            source: InSource::Null,
            bit_count: 8,
        });
        sm.isr = 0xFF;
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        // Shift right by 8: ISR = 0xFF >> 8 = 0, plus 0 << 24 = 0
        assert_eq!(sm.isr, 0xFF >> 8);
        assert_eq!(sm.isr_shift_count, 8);
    }

    #[test]
    fn in_x_shift_left() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.in_shift_right = false;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.x = 0xAB;
        // IN X 8: shift 8 bits from X (low 8 = 0xAB) into ISR from the right
        let instr = make_instr(Opcode::In {
            source: InSource::X,
            bit_count: 8,
        });
        sm.isr = 0;
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        // Shift left by 8: ISR = 0 << 8 | 0xAB = 0xAB
        assert_eq!(sm.isr, 0xAB);
        assert_eq!(sm.isr_shift_count, 8);
    }

    #[test]
    fn in_autopush() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.autopush = true;
        config.push_threshold = 8;
        config.in_shift_right = true;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.x = 0xFF;
        let instr = make_instr(Opcode::In {
            source: InSource::X,
            bit_count: 8,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);

        // Should have autopushed ISR to RX FIFO and reset ISR
        assert_eq!(fifo.rx_level(), 1);
        assert_eq!(sm.isr, 0);
        assert_eq!(sm.isr_shift_count, 0);
    }

    #[test]
    fn in_autopush_stalls_when_full() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.autopush = true;
        config.push_threshold = 8;
        config.in_shift_right = true;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // Fill RX FIFO
        for _ in 0..4 {
            fifo.rx_push(0);
        }

        sm.x = 0xFF;
        let instr = make_instr(Opcode::In {
            source: InSource::X,
            bit_count: 8,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::PushFull));
    }

    // =====================================================================
    // OUT tests
    // =====================================================================

    #[test]
    fn out_pins_shift_right() {
        let mut sm = test_sm();
        sm.osr_shift_count = 0; // reset from default 32
        let mut config = test_config();
        config.out_shift_right = true;
        config.out_base = 0;
        config.out_count = 8;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.osr = 0xABCD1234;
        let instr = make_instr(Opcode::Out {
            destination: OutDestination::Pins,
            bit_count: 8,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);

        // Low 8 bits of OSR = 0x34 → pins
        assert_eq!(gpio.pin_values & 0xFF, 0x34);
        assert_eq!(sm.osr, 0xABCD1234 >> 8);
        assert_eq!(sm.osr_shift_count, 8);
    }

    #[test]
    fn out_x() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.out_shift_right = true;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.osr = 0x0000_00FF;
        let instr = make_instr(Opcode::Out {
            destination: OutDestination::X,
            bit_count: 8,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.x, 0xFF);
    }

    #[test]
    fn out_autopull() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.autopull = true;
        config.pull_threshold = 32;
        config.out_shift_right = true;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // OSR fully shifted out (shift_count = 32)
        sm.osr_shift_count = 32;
        fifo.tx_push(0xDEADBEEF);

        let instr = make_instr(Opcode::Out {
            destination: OutDestination::Null,
            bit_count: 32,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);

        // Should have auto-pulled, then shifted out
        assert!(fifo.tx_empty());
    }

    #[test]
    fn out_autopull_stalls_when_empty() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.autopull = true;
        config.pull_threshold = 32;
        config.out_shift_right = true;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.osr_shift_count = 32;
        // TX FIFO empty

        let instr = make_instr(Opcode::Out {
            destination: OutDestination::Null,
            bit_count: 32,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::PullEmpty));
    }

    #[test]
    fn out_pc() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.out_shift_right = true;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.osr = 15;
        let instr = make_instr(Opcode::Out {
            destination: OutDestination::Pc,
            bit_count: 5,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 15); // PC set directly, not advanced
    }

    // =====================================================================
    // PUSH tests
    // =====================================================================

    #[test]
    fn push_unconditional() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.isr = 0x12345678;
        sm.isr_shift_count = 32;
        let instr = make_instr(Opcode::Push {
            if_full: false,
            block: true,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(fifo.rx_pop(), Some(0x12345678));
        assert_eq!(sm.isr, 0);
        assert_eq!(sm.isr_shift_count, 0);
    }

    #[test]
    fn push_block_stalls_when_full() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        for _ in 0..4 {
            fifo.rx_push(0);
        }

        sm.isr = 0xAA;
        let instr = make_instr(Opcode::Push {
            if_full: false,
            block: true,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::PushFull));
    }

    #[test]
    fn push_noblock_discards_when_full() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        for _ in 0..4 {
            fifo.rx_push(0);
        }

        sm.isr = 0xAA;
        let instr = make_instr(Opcode::Push {
            if_full: false,
            block: false,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::OkRxDrop); // Data dropped, caller sets RXSTALL
        assert_eq!(sm.pc, 1); // PC advanced
    }

    #[test]
    fn push_if_full_skips() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.push_threshold = 16;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.isr_shift_count = 8; // < threshold 16
        let instr = make_instr(Opcode::Push {
            if_full: true,
            block: true,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert!(fifo.rx_empty()); // Not pushed
        assert_eq!(sm.pc, 1); // PC advanced (NOP)
    }

    // =====================================================================
    // PULL tests
    // =====================================================================

    #[test]
    fn pull_unconditional() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        fifo.tx_push(0xCAFEBABE);
        let instr = make_instr(Opcode::Pull {
            if_empty: false,
            block: true,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.osr, 0xCAFEBABE);
        assert_eq!(sm.osr_shift_count, 0);
    }

    #[test]
    fn pull_block_stalls_when_empty() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Pull {
            if_empty: false,
            block: true,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::PullEmpty));
    }

    #[test]
    fn pull_noblock_copies_x() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.x = 0x42;
        let instr = make_instr(Opcode::Pull {
            if_empty: false,
            block: false,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.osr, 0x42); // Copied from X
    }

    #[test]
    fn pull_if_empty_skips() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.pull_threshold = 32;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.osr_shift_count = 0; // Not empty (< threshold)
        let instr = make_instr(Opcode::Pull {
            if_empty: true,
            block: true,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.pc, 1); // Skipped, PC advanced
    }

    // =====================================================================
    // MOV tests
    // =====================================================================

    #[test]
    fn mov_x_to_y() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.x = 0xBEEF;
        let instr = make_instr(Opcode::Mov {
            destination: MovDestination::Y,
            op: MovOp::None,
            source: MovSource::X,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.y, 0xBEEF);
    }

    #[test]
    fn mov_invert() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.x = 0;
        let instr = make_instr(Opcode::Mov {
            destination: MovDestination::Y,
            op: MovOp::Invert,
            source: MovSource::X,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.y, 0xFFFFFFFF);
    }

    #[test]
    fn mov_bit_reverse() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.x = 0x80000000;
        let instr = make_instr(Opcode::Mov {
            destination: MovDestination::Y,
            op: MovOp::BitReverse,
            source: MovSource::X,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.y, 1); // bit 31 → bit 0
    }

    #[test]
    fn mov_to_pc() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.x = 20;
        let instr = make_instr(Opcode::Mov {
            destination: MovDestination::Pc,
            op: MovOp::None,
            source: MovSource::X,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 20);
    }

    #[test]
    fn mov_null_to_isr_clears() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        sm.isr = 0xFFFF;
        sm.isr_shift_count = 16;
        let instr = make_instr(Opcode::Mov {
            destination: MovDestination::Isr,
            op: MovOp::None,
            source: MovSource::Null,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.isr, 0);
        assert_eq!(sm.isr_shift_count, 0);
    }

    #[test]
    fn mov_status_tx_level() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.status_sel_rx = false;
        config.status_n = 2;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // TX level = 0 < 2 → all 1s
        let instr = make_instr(Opcode::Mov {
            destination: MovDestination::X,
            op: MovOp::None,
            source: MovSource::Status,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.x, u32::MAX);

        // TX level = 3 >= 2 → 0
        fifo.tx_push(1);
        fifo.tx_push(2);
        fifo.tx_push(3);
        sm.pc = 0;
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.x, 0);
    }

    // =====================================================================
    // IRQ tests
    // =====================================================================

    #[test]
    fn irq_set() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Irq {
            clear: false,
            wait: false,
            relative: false,
            index: 3,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(irq, 1 << 3);
    }

    #[test]
    fn irq_clear() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0xFF;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Irq {
            clear: true,
            wait: false,
            relative: false,
            index: 5,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(irq, !(1 << 5));
    }

    #[test]
    fn irq_set_wait_stalls() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Irq {
            clear: false,
            wait: true,
            relative: false,
            index: 0,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::IrqWait(0)));
        assert_eq!(irq, 1); // Flag was set
        assert_eq!(sm.stall, Some(StallReason::IrqWait(0))); // Latched
    }

    #[test]
    fn irq_relative() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // SM index 3, IRQ index 2, relative:
        // bit2 = 0 (index & 4 = 0), low2 = (2 + 3) % 4 = 1 → irq_num = 1
        let instr = make_instr(Opcode::Irq {
            clear: false,
            wait: false,
            relative: true,
            index: 2,
        });
        execute_instruction(
            &mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0, 3,
        );
        assert_eq!(irq, 1 << 1);
    }

    // =====================================================================
    // PC wrap tests
    // =====================================================================

    #[test]
    fn pc_wraps_at_wrap_top() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.wrap_top = 5;
        config.wrap_bottom = 2;
        sm.pc = 5; // at wrap_top
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // NOP-like instruction (SET X 0)
        let instr = make_instr(Opcode::Set {
            destination: SetDestination::X,
            data: 0,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 2); // wrapped to wrap_bottom
    }

    #[test]
    fn pc_no_wrap_before_top() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.wrap_top = 5;
        config.wrap_bottom = 2;
        sm.pc = 4;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Set {
            destination: SetDestination::X,
            data: 0,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 5); // normal advance
    }

    // =====================================================================
    // Side-set application
    // =====================================================================

    #[test]
    fn apply_side_set_pins() {
        let mut config = test_config();
        config.side_set = SideSetConfig {
            count: 1,
            optional: false,
        };
        config.sideset_base = 10;
        let mut gpio = GpioPending::new();

        let instr = PioInstruction {
            opcode: Opcode::Set {
                destination: SetDestination::X,
                data: 0,
            },
            delay: 0,
            side_set: Some(1),
        };
        apply_side_set(&config, &instr, &mut gpio);
        assert_eq!(gpio.pin_mask & (1 << 10), 1 << 10);
        assert_eq!(gpio.pin_values & (1 << 10), 1 << 10);
    }

    #[test]
    fn apply_side_set_pindirs() {
        let mut config = test_config();
        config.side_set = SideSetConfig {
            count: 1,
            optional: false,
        };
        config.sideset_base = 5;
        config.side_set_pindirs = true;
        let mut gpio = GpioPending::new();

        let instr = PioInstruction {
            opcode: Opcode::Set {
                destination: SetDestination::X,
                data: 0,
            },
            delay: 0,
            side_set: Some(1),
        };
        apply_side_set(&config, &instr, &mut gpio);
        assert_eq!(gpio.pindir_mask & (1 << 5), 1 << 5);
        assert_eq!(gpio.pindir_values & (1 << 5), 1 << 5);
    }

    // =====================================================================
    // Forced execution
    // =====================================================================

    #[test]
    fn exec_forced_set_x() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // SET X, 5: 111_00000_00100101 = 0xe025 (opcode=7, dst=X(1), data=5)
        // Actually: SET dst=1(X) data=5 → operands = (1<<5)|5 = 0x25
        // opcode bits = 0b111 << 13 = 0xE000
        // 0xE000 | 0x0025 = 0xE025
        let result = exec_forced(
            &mut sm, &config, 0xE025, &mut fifo, &mut irq, &mut gpio, 0, 0,
        );
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.x, 5);
    }

    #[test]
    fn exec_forced_works_disabled() {
        let mut sm = test_sm();
        sm.enabled = false; // SM disabled
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let result = exec_forced(
            &mut sm, &config, 0xE025, &mut fifo, &mut irq, &mut gpio, 0, 0,
        );
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.x, 5); // Still works even when disabled
    }

    // =====================================================================
    // GpioPending helpers
    // =====================================================================

    #[test]
    fn pin_mask_basic() {
        assert_eq!(pin_mask(0, 1), 0b1);
        assert_eq!(pin_mask(0, 4), 0b1111);
        assert_eq!(pin_mask(2, 3), 0b11100);
    }

    #[test]
    fn pin_mask_wraps() {
        // Base 31, count 2: pin 31 and pin 0 (wraps at 32)
        let mask = pin_mask(31, 2);
        assert_eq!(mask, (1u32 << 31) | (1u32 << 0));
    }

    #[test]
    fn read_pins_basic() {
        // Read 4 pins starting at pin 8 from gpio_in
        let gpio_in = 0b1010_00000000u32; // pins 9,11 high
        let val = read_pins(gpio_in, 8, 4);
        // After rotating right by 8: bit0=pin8, bit1=pin9, bit2=pin10, bit3=pin11
        // pin8=0, pin9=1, pin10=0, pin11=1 → 0b1010
        assert_eq!(val, 0b1010);
    }

    // =====================================================================
    // Real PIO program: blink (SET-based pin toggle)
    // =====================================================================

    #[test]
    fn real_program_blink_loop() {
        // From pico-examples blink.pio:
        //   .program blink
        //       pull block      ; Get delay count from TX FIFO
        //       out y, 32       ; Move to Y for countdown
        //       set pins, 1     ; Turn LED on
        //   lp1:
        //       jmp y-- lp1     ; Delay
        //       pull block
        //       out y, 32
        //       set pins, 0     ; Turn LED off
        //   lp2:
        //       jmp y-- lp2     ; Delay
        //
        // wrap_top=8 (inclusive), wrap_bottom=0
        //
        // Assembled: [0x80a0, 0x6040, 0xe001, 0x0083, 0x80a0, 0x6040, 0xe000, 0x0087]
        // (This uses OUT Y,32 which is shift_right, 32 bits)

        let mut sm = test_sm();
        let mut config = test_config();
        config.out_shift_right = true;
        config.pull_threshold = 32;
        config.set_base = 25;
        config.set_count = 1;
        config.wrap_top = 7;
        config.wrap_bottom = 0;

        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // Push a delay count of 2 into TX FIFO
        fifo.tx_push(2);
        fifo.tx_push(2);

        // PULL BLOCK (0x80a0 = PULL block, not if_empty)
        let instr = make_instr(Opcode::Pull {
            if_empty: false,
            block: true,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.osr, 2);

        // OUT Y, 32
        let instr = make_instr(Opcode::Out {
            destination: OutDestination::Y,
            bit_count: 32,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.y, 2);

        // SET PINS, 1
        let instr = make_instr(Opcode::Set {
            destination: SetDestination::Pins,
            data: 1,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(gpio.pin_values & (1 << 25), 1 << 25); // pin 25 on

        // JMP Y-- (Y=2 → 1 → 0, two iterations)
        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::YDec,
            address: 3,
        });
        sm.pc = 3; // simulate being at instruction 3
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 3); // Y was 2, taken, Y now 1
        assert_eq!(sm.y, 1);

        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 3); // Y was 1, taken, Y now 0
        assert_eq!(sm.y, 0);

        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 4); // Y was 0, not taken, advance
        assert_eq!(sm.y, u32::MAX); // wrapping decrement
    }

    // =====================================================================
    // Real PIO program: ws2812 (side-set + shift left)
    // =====================================================================

    #[test]
    fn ws2812_out_shift_left() {
        // WS2812 uses OUT shift left, PULL with autopull threshold=24
        let mut sm = test_sm();
        let mut config = test_config();
        config.out_shift_right = false; // shift left!
        config.autopull = true;
        config.pull_threshold = 24;
        config.out_base = 0;
        config.out_count = 1;
        config.side_set = SideSetConfig {
            count: 1,
            optional: false,
        };
        config.sideset_base = 0;

        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // Load a GRB pixel value (MSB-first): bit31=1
        fifo.tx_push(0x80000000);

        // First OUT: autopull should fire, then shift left 1 bit
        sm.osr_shift_count = 32; // force autopull
        let instr = make_instr(Opcode::Out {
            destination: OutDestination::X,
            bit_count: 1,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        // Shift left: MSB (bit31) of OSR goes to X
        assert_eq!(sm.x, 1);

        // Second OUT: next bit is 0
        let instr = make_instr(Opcode::Out {
            destination: OutDestination::X,
            bit_count: 1,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.x, 0);
    }

    // =====================================================================
    // Defensive tests: contract verification (smart-friend review findings)
    // =====================================================================

    // --- P1: PC contract — all instructions advance PC on success ---

    #[test]
    fn wait_gpio_advances_pc_on_success() {
        let mut sm = test_sm();
        sm.pc = 5;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Wait {
            polarity: true,
            source: WaitSource::Gpio,
            index: 0,
            relative: false,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 1); // pin 0 high
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.pc, 6); // PC advanced
    }

    #[test]
    fn wait_stall_does_not_advance_pc() {
        let mut sm = test_sm();
        sm.pc = 5;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Wait {
            polarity: true,
            source: WaitSource::Gpio,
            index: 0,
            relative: false,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0); // pin 0 low
        assert_eq!(result, ExecResult::Stall(StallReason::Wait));
        assert_eq!(sm.pc, 5); // PC unchanged
    }

    #[test]
    fn irq_set_advances_pc() {
        let mut sm = test_sm();
        sm.pc = 3;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Irq {
            clear: false,
            wait: false,
            relative: false,
            index: 0,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 4); // PC advanced
    }

    #[test]
    fn irq_clear_advances_pc() {
        let mut sm = test_sm();
        sm.pc = 3;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0xFF;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Irq {
            clear: true,
            wait: false,
            relative: false,
            index: 2,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 4);
    }

    // --- P2: IRQ wait stall is latched ---

    #[test]
    fn irq_wait_latches_stall_state() {
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Irq {
            clear: false,
            wait: true,
            relative: false,
            index: 2,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::IrqWait(2)));
        assert_eq!(sm.stall, Some(StallReason::IrqWait(2)));
        assert_eq!(irq & (1 << 2), 1 << 2); // Flag was set
    }

    // --- P3: relative IRQ preserves bit2 ---

    #[test]
    fn irq_relative_preserves_bit2() {
        // index=5 (0b101), SM=2: bit2=1 preserved, low2 = (1+2)%4 = 3 → irq = 0b111 = 7
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Irq {
            clear: false,
            wait: false,
            relative: true,
            index: 5,
        });
        execute_instruction(
            &mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0, 2,
        );
        assert_eq!(irq, 1 << 7); // bit2 preserved: (5 & 4) | ((1+2)%4) = 4|3 = 7
    }

    #[test]
    fn irq_relative_bit2_zero() {
        // index=1 (0b001), SM=3: bit2=0, low2 = (1+3)%4 = 0 → irq = 0
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Irq {
            clear: false,
            wait: false,
            relative: true,
            index: 1,
        });
        execute_instruction(
            &mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0, 3,
        );
        assert_eq!(irq, 1 << 0);
    }

    #[test]
    fn wait_irq_relative_preserves_bit2() {
        // WAIT 1 IRQ 4 REL, SM=1: bit2=1, low2=(0+1)%4=1 → irq=5
        let mut sm = test_sm();
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 1 << 5; // IRQ 5 set
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Wait {
            polarity: true,
            source: WaitSource::Irq,
            index: 4,
            relative: true,
        });
        let result = execute_instruction(
            &mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0, 1,
        );
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(irq & (1 << 5), 0); // IRQ 5 cleared
    }

    // --- P4: forced execution does not advance PC ---

    #[test]
    fn forced_exec_does_not_advance_pc() {
        let mut sm = test_sm();
        sm.pc = 10;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // SET X, 7 (forced)
        exec_forced(
            &mut sm, &config, 0xE027, &mut fifo, &mut irq, &mut gpio, 0, 0,
        );
        assert_eq!(sm.x, 7);
        assert_eq!(sm.pc, 10); // PC unchanged!
    }

    #[test]
    fn forced_jmp_does_set_pc() {
        let mut sm = test_sm();
        sm.pc = 10;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // JMP always 5 (forced) — JMP explicitly sets PC
        exec_forced(
            &mut sm, &config, 0x0005, &mut fifo, &mut irq, &mut gpio, 0, 0,
        );
        assert_eq!(sm.pc, 5); // PC set by JMP
    }

    // --- P5: fresh SM has shift counters at 32 ---

    #[test]
    fn fresh_sm_shift_counts() {
        let sm = SmState::new();
        assert_eq!(sm.osr_shift_count, 32); // OSR starts "empty" (fully shifted out)
        assert_eq!(sm.isr_shift_count, 0); // ISR starts empty (no bits shifted in)
    }

    #[test]
    fn fresh_sm_jmp_not_osre_falls_through() {
        // Fresh SM: osr_shift_count=32 >= threshold → OSR is "empty" → !OSRE is false
        let mut sm = test_sm(); // osr_shift_count = 32
        let mut config = test_config();
        config.pull_threshold = 32;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::NotOsre,
            address: 20,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 1); // NOT taken — OSR is empty on fresh SM
    }

    #[test]
    fn fresh_sm_autopull_triggers_on_first_out() {
        // Fresh SM: osr_shift_count=32 → autopull fires immediately
        let mut sm = test_sm();
        let mut config = test_config();
        config.autopull = true;
        config.pull_threshold = 32;
        config.out_shift_right = true;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        fifo.tx_push(0xDEADBEEF);
        let instr = make_instr(Opcode::Out {
            destination: OutDestination::X,
            bit_count: 32,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.x, 0xDEADBEEF); // Auto-pulled and shifted out
    }

    // --- P6: WAIT PIN uses IN_BASE ---

    #[test]
    fn wait_pin_uses_in_base() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.in_base = 10;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // WAIT 1 PIN 3: pin = (10+3) % 32 = 13
        let instr = make_instr(Opcode::Wait {
            polarity: true,
            source: WaitSource::Pin,
            index: 3,
            relative: false,
        });
        // GPIO pin 13 high
        let result = exec(
            &mut sm,
            &config,
            &instr,
            &mut fifo,
            &mut irq,
            &mut gpio,
            1 << 13,
        );
        assert_eq!(result, ExecResult::Ok);

        // GPIO pin 13 low → stall
        sm.pc = 0;
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::Wait));
    }

    // --- GPIO wrap tests ---

    #[test]
    fn set_pins_wraps_at_32() {
        let mut sm = test_sm();
        let mut config = test_config();
        config.set_base = 30;
        config.set_count = 4;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // SET PINS, 0b1010 at base=30, count=4: pins 30,31,0,1
        let instr = make_instr(Opcode::Set {
            destination: SetDestination::Pins,
            data: 0b1010,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);

        let expected_mask = (1u32 << 30) | (1u32 << 31) | (1u32 << 0) | (1u32 << 1);
        assert_eq!(gpio.pin_mask, expected_mask);
        // value 0b1010 at base 30: bit0→pin30=0, bit1→pin31=1, bit2→pin0=0, bit3→pin1=1
        let expected_values = (1u32 << 31) | (1u32 << 1);
        assert_eq!(gpio.pin_values, expected_values);
    }

    // --- Real blink.pio program (actual instructions) ---

    #[test]
    fn real_program_blink_pio_full() {
        // Actual blink.pio from pico-examples:
        //   pull block      ; addr 0
        //   out y, 32       ; addr 1
        //   mov x, y        ; addr 2 (wrap_target)
        //   set pins, 1     ; addr 3
        //   jmp x-- 4       ; addr 4 (lp1)
        //   mov x, y        ; addr 5
        //   set pins, 0     ; addr 6
        //   jmp x-- 7       ; addr 7 (lp2)
        //   wrap_top=7, wrap_bottom=2

        let mut sm = test_sm();
        let mut config = test_config();
        config.out_shift_right = true;
        config.set_base = 25;
        config.set_count = 1;
        config.wrap_top = 7;
        config.wrap_bottom = 2;

        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // Push delay count = 2
        fifo.tx_push(2);

        // addr 0: PULL BLOCK
        sm.pc = 0;
        let instr = make_instr(Opcode::Pull {
            if_empty: false,
            block: true,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.osr, 2);
        assert_eq!(sm.pc, 1);

        // addr 1: OUT Y, 32
        let instr = make_instr(Opcode::Out {
            destination: OutDestination::Y,
            bit_count: 32,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.y, 2);
        assert_eq!(sm.pc, 2);

        // addr 2: MOV X, Y
        let instr = make_instr(Opcode::Mov {
            destination: MovDestination::X,
            op: MovOp::None,
            source: MovSource::Y,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.x, 2);
        assert_eq!(sm.pc, 3);

        // addr 3: SET PINS, 1 (LED on)
        let instr = make_instr(Opcode::Set {
            destination: SetDestination::Pins,
            data: 1,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(gpio.pin_values & (1 << 25), 1 << 25);
        assert_eq!(sm.pc, 4);

        // addr 4: JMP X-- 4 (x=2 → taken, x becomes 1)
        sm.pc = 4;
        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::XDec,
            address: 4,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 4);
        assert_eq!(sm.x, 1);

        // addr 4: JMP X-- 4 (x=1 → taken, x becomes 0)
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 4);
        assert_eq!(sm.x, 0);

        // addr 4: JMP X-- 4 (x=0 → not taken, x wraps to MAX, advance to 5)
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 5);

        // addr 5: MOV X, Y (restore delay)
        let instr = make_instr(Opcode::Mov {
            destination: MovDestination::X,
            op: MovOp::None,
            source: MovSource::Y,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.x, 2);
        assert_eq!(sm.pc, 6);

        // addr 6: SET PINS, 0 (LED off)
        let instr = make_instr(Opcode::Set {
            destination: SetDestination::Pins,
            data: 0,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(gpio.pin_values & (1 << 25), 0);
        assert_eq!(sm.pc, 7);

        // addr 7: JMP X-- 7 (x=2 → taken)
        sm.pc = 7;
        let instr = make_instr(Opcode::Jmp {
            condition: JmpCondition::XDec,
            address: 7,
        });
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 7);
        // After full countdown, wrap to wrap_bottom
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0); // x=0→not taken→pc=8...
        // Actually: x=1 → taken, x=0
        // Then: x=0 → not taken → advance_pc from 7 → wrap_top is 7 → wraps to 2
        assert_eq!(sm.x, 0);
        exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(sm.pc, 2); // Wrapped back to wrap_bottom!
    }

    // --- Code-review fix: IN+autopush stall does NOT corrupt ISR ---

    #[test]
    fn in_autopush_stall_does_not_shift() {
        // P1: When autopush would trigger but RX FIFO is full, IN must stall
        // WITHOUT shifting data into ISR. On retry (after FIFO space freed),
        // the shift happens exactly once.
        let mut sm = test_sm();
        let mut config = test_config();
        config.autopush = true;
        config.push_threshold = 8; // Effective threshold = 8
        config.in_shift_right = false;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // Fill RX FIFO to capacity
        for _ in 0..4 {
            fifo.rx_push(0);
        }
        assert!(fifo.rx_full());

        sm.x = 0xAB;
        sm.isr = 0;
        // isr_shift_count defaults to 0

        // IN X, 8: would push threshold (0+8 >= 8), but FIFO full → stall
        let instr = make_instr(Opcode::In {
            source: InSource::X,
            bit_count: 8,
        });
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Stall(StallReason::PushFull));

        // ISR must NOT have been modified (data not shifted in)
        assert_eq!(sm.isr, 0);
        assert_eq!(sm.isr_shift_count, 0);

        // Free space in FIFO: pop all existing items
        while fifo.rx_pop().is_some() {}
        assert!(!fifo.rx_full());

        // Retry: now succeeds, data shifted exactly once
        let result = exec(&mut sm, &config, &instr, &mut fifo, &mut irq, &mut gpio, 0);
        assert_eq!(result, ExecResult::Ok);
        assert_eq!(sm.isr, 0); // autopush cleared ISR after push
        assert_eq!(sm.isr_shift_count, 0); // autopush reset count
        // The pushed value should be 0xAB (shifted left into ISR then pushed)
        let pushed = fifo.rx_pop().unwrap();
        assert_eq!(pushed, 0xAB);
    }

    // --- Code-review fix: ISR shift count starts at 0 ---

    #[test]
    fn fresh_sm_isr_starts_empty() {
        // P2: ISR starts empty (0 bits shifted in), unlike OSR which starts
        // "empty" meaning fully shifted out (count=32).
        let sm = SmState::new();
        assert_eq!(sm.isr_shift_count, 0); // No bits shifted in
        assert_eq!(sm.isr, 0);
        assert_eq!(sm.osr_shift_count, 32); // OSR "empty" = fully consumed
    }

    // --- Code-review fix: forced conditional JMP fall-through ---

    #[test]
    fn exec_forced_conditional_jmp_fallthrough_no_advance() {
        // P3: A forced JMP whose condition is NOT met should NOT advance PC.
        let mut sm = test_sm();
        sm.pc = 10;
        sm.x = 0; // X == 0, so JMP !X is true, but JMP X-- is NOT taken
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // JMP X--, target=20: X=0 → not taken (falls through)
        // X gets decremented to 0xFFFFFFFF as side effect
        let raw = encode(
            &PioInstruction {
                opcode: Opcode::Jmp {
                    condition: JmpCondition::XDec,
                    address: 20,
                },
                delay: 0,
                side_set: None,
            },
            config.side_set,
        );
        exec_forced(&mut sm, &config, raw, &mut fifo, &mut irq, &mut gpio, 0, 0);
        // PC must NOT advance (forced instruction)
        assert_eq!(sm.pc, 10);
    }

    #[test]
    fn exec_forced_jmp_taken_keeps_target() {
        // A forced JMP whose condition IS met should set PC to target.
        let mut sm = test_sm();
        sm.pc = 10;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // JMP Always, target=5
        let raw = encode(
            &PioInstruction {
                opcode: Opcode::Jmp {
                    condition: JmpCondition::Always,
                    address: 5,
                },
                delay: 0,
                side_set: None,
            },
            config.side_set,
        );
        exec_forced(&mut sm, &config, raw, &mut fifo, &mut irq, &mut gpio, 0, 0);
        assert_eq!(sm.pc, 5); // PC set to JMP target
    }

    #[test]
    fn exec_forced_jmp_to_natural_next_keeps_target() {
        // Edge case (Codex P2b): forced JMP Always to address == saved_pc + 1.
        // This is an explicit PC write, so PC should be set to target.
        let mut sm = test_sm();
        sm.pc = 10;
        let config = test_config();
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // JMP Always, target=11 (== natural next from PC 10)
        let raw = encode(
            &PioInstruction {
                opcode: Opcode::Jmp {
                    condition: JmpCondition::Always,
                    address: 11,
                },
                delay: 0,
                side_set: None,
            },
            config.side_set,
        );
        exec_forced(&mut sm, &config, raw, &mut fifo, &mut irq, &mut gpio, 0, 0);
        assert_eq!(sm.pc, 11); // JMP was taken → PC = target
    }

    #[test]
    fn exec_forced_set_from_above_wrap_top() {
        // Edge case (Codex P2a): forced SET when PC > wrap_top (e.g., after JMP).
        // PC should remain unchanged.
        let mut sm = test_sm();
        sm.pc = 20; // Above wrap_top (default 31, but test with custom)
        let mut config = test_config();
        config.wrap_top = 15;
        config.wrap_bottom = 5;
        let mut fifo = PioFifo::new();
        let mut irq = 0u8;
        let mut gpio = GpioPending::new();

        // SET X, 7 — should NOT advance PC
        let raw = encode(
            &PioInstruction {
                opcode: Opcode::Set {
                    destination: SetDestination::X,
                    data: 7,
                },
                delay: 0,
                side_set: None,
            },
            config.side_set,
        );
        exec_forced(&mut sm, &config, raw, &mut fifo, &mut irq, &mut gpio, 0, 0);
        assert_eq!(sm.pc, 20); // PC unchanged
        assert_eq!(sm.x, 7); // But SET took effect
    }

    // --- resolve_irq_relative unit tests ---

    #[test]
    fn resolve_irq_relative_cases() {
        // Low indices (bit2=0)
        assert_eq!(resolve_irq_relative(0, 0), 0);
        assert_eq!(resolve_irq_relative(0, 1), 1);
        assert_eq!(resolve_irq_relative(0, 3), 3);
        assert_eq!(resolve_irq_relative(1, 3), 0); // (1+3)%4=0
        assert_eq!(resolve_irq_relative(3, 3), 2); // (3+3)%4=2

        // High indices (bit2=1, preserved)
        assert_eq!(resolve_irq_relative(4, 0), 4); // bit2=1, low2=(0+0)%4=0
        assert_eq!(resolve_irq_relative(4, 1), 5); // bit2=1, low2=(0+1)%4=1
        assert_eq!(resolve_irq_relative(5, 2), 7); // bit2=1, low2=(1+2)%4=3
        assert_eq!(resolve_irq_relative(7, 3), 6); // bit2=1, low2=(3+3)%4=2
    }
}
