//! Debug control API for external debugger integration.
//!
//! `DebugTarget` trait defines the interface for debugger control operations
//! (halt, resume, step, register/memory access, breakpoints). This is separate
//! from `BoardSystem` (observation-only) — see DESIGN.md §9.1.
//!
//! Architecture:
//! ```text
//! DebugTarget (arch-independent)
//!   ├── GDB RSP server (universal, no CoreSight)
//!   └── ARM debug fabric → probe-rs adapter (ARM-only)
//! ```

use crate::time::Tick;

/// Identifies a core in a multi-core system.
///
/// RP2040 has 2 cores (0, 1). ATmega328P has 1 core (0).
/// GDB represents each core as a thread; this ID maps to GDB thread IDs.
pub type CoreId = u8;

/// Register identifier, architecture-independent.
///
/// ARM Cortex-M0+: 0..=15 are r0-r15 (r13=sp, r14=lr, r15=pc), 16=xpsr,
///   17=msp, 18=psp, 19=primask, 20=basepri, 21=faultmask, 22=control.
/// AVR: 0..=31 are r0-r31, 32=SREG, 33=SP, 34=PC.
pub type RegisterId = u16;

/// Breakpoint identifier returned by `set_breakpoint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BreakpointId(pub u32);

/// Reason the target stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    /// Halted by debugger request (`halt()`).
    HaltRequest,
    /// Hit a breakpoint at the given address.
    Breakpoint(u32),
    /// Completed a single step.
    SingleStep,
    /// Target hit a fatal error (e.g., invalid instruction, stack overflow).
    Error(String),
}

/// Architecture-independent debug control trait.
///
/// Implementors: `Rp2040System`, `Atmega328pSystem` (via board wrappers).
///
/// This trait provides debugger control operations. For observation
/// (UART, LED, GPIO, tick), use `BoardSystem` instead.
pub trait DebugTarget {
    // -- Execution control --

    /// Request the target to halt as soon as possible.
    ///
    /// The halt takes effect at the next instruction boundary. If the target
    /// is already halted, this is a no-op.
    fn halt(&mut self, core: CoreId);

    /// Resume execution. The target runs until halted, a breakpoint is hit,
    /// or an error occurs.
    fn resume(&mut self, core: CoreId);

    /// Execute exactly one CPU instruction on the given core.
    ///
    /// Peripherals (DMA, PIO, Timer) advance within the same tick as needed.
    /// Returns the stop reason (always `SingleStep` on success).
    fn single_step(&mut self, core: CoreId) -> StopReason;

    /// Perform a full system reset (CPU, peripherals, memory state).
    ///
    /// Unlike `load_elf()` on `BoardSystem`, this guarantees a clean reset
    /// without requiring board reconstruction.
    fn reset(&mut self);

    /// Whether the given core is currently halted (by debugger or error).
    fn is_halted(&self, core: CoreId) -> bool;

    // -- Register access --

    /// Read a core register. Returns `None` if the register ID is invalid
    /// for this architecture.
    fn read_register(&self, core: CoreId, reg: RegisterId) -> Option<u32>;

    /// Write a core register. Returns `false` if the register ID is invalid.
    fn write_register(&mut self, core: CoreId, reg: RegisterId, value: u32) -> bool;

    /// Number of registers available for this architecture.
    fn register_count(&self) -> RegisterId;

    // -- Memory access --

    /// Read `buf.len()` bytes from target memory starting at `addr`.
    ///
    /// Returns the number of bytes actually read (may be less if address
    /// is out of range). Reads are performed in the stopped state; behavior
    /// during execution is undefined.
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize;

    /// Write `data` to target memory starting at `addr`.
    ///
    /// Returns the number of bytes actually written.
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize;

    // -- Breakpoints --

    /// Set a software breakpoint at the given address.
    ///
    /// Returns `Some(id)` on success, `None` if no more breakpoints are
    /// available or the address is invalid.
    fn set_breakpoint(&mut self, addr: u32) -> Option<BreakpointId>;

    /// Remove a previously set breakpoint. Returns `false` if the ID is invalid.
    fn clear_breakpoint(&mut self, id: BreakpointId) -> bool;

    // -- System info --

    /// Number of cores in the system. RP2040: 2, ATmega328P: 1.
    fn core_count(&self) -> CoreId;

    /// Current virtual tick.
    fn current_tick(&self) -> Tick;

    // -- Batch execution with halt support --

    /// Run the target until halted, a breakpoint is hit, or `tick_limit` is reached.
    ///
    /// This is the primary execution driver for debugger "continue" commands.
    /// Internally uses small-batch execution, checking `halt_requested` at
    /// instruction boundaries for responsive debugger interaction.
    ///
    /// Returns the stop reason when execution stops.
    fn run_until_stop(&mut self, tick_limit: Tick) -> StopReason;
}
