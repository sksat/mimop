//! Debug control API for external debugger integration.
//!
//! `DebugTarget` trait defines the interface for debugger control operations
//! (halt, resume, step, register/memory access, breakpoints). This is separate
//! from `Board` (observation-only) — see DESIGN.md §9.1.
//!
//! Architecture:
//! ```text
//! DebugTarget (arch-independent)
//!   ├── GDB RSP server (universal, no CoreSight)
//!   └── ARM debug fabric → probe-rs adapter (ARM-only)
//! ```

use crate::time::Tick;
mod session;
pub use session::DebugState;

/// Identifies a core in a multi-core system.
///
/// RP2040 has 2 cores (0, 1). ATmega328P has 1 core (0).
/// GDB represents each core as a thread; this ID maps to GDB thread IDs.
pub type CoreId = u8;

/// Register identifier, architecture-independent.
///
/// ARM M-profile (see [`arm_reg`]): 0..=15 are r0-r15 (r13=sp, r14=lr, r15=pc), 16=xpsr,
///   17=msp, 18=psp, 19=primask, 20=basepri, 21=faultmask, 22=control. With an FPU, 0x21=FPSCR and 0x40..=0x5f=S0..S31.
/// AVR: 0..=31 are r0-r31, 32=SREG, 33=SP, 34=PC.
pub type RegisterId = u16;

/// Breakpoint identifier returned by `set_breakpoint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BreakpointId(pub u32);

/// Reason the target stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    /// Target clocks stopped until an external wake input arrives.
    Dormant,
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
/// (UART, LED, GPIO, tick), use `Board` instead.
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
    /// Unlike `load_elf()` on `Board`, this guarantees a clean reset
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

    /// Exclusive upper bound on register IDs. Some IDs below it may be unsupported.
    fn register_count(&self) -> RegisterId;

    // -- Memory access --

    /// Read `buf.len()` bytes from target memory starting at `addr`.
    ///
    /// Returns the number of bytes actually read (may be less if address
    /// is out of range). Reads are performed in the stopped state; behavior
    /// during execution is undefined.
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize;
    /// Probe reads may have MMIO read side effects.
    fn read_memory_mut(&mut self, addr: u32, buf: &mut [u8]) -> usize {
        self.read_memory(addr, buf)
    }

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

/// M-profile debugger IDs. Only the FP extension here uses the DCRSR
/// REGSEL encoding directly (DDI0403E C1.6.3). System registers retain
/// their individual debugger IDs even where DCRSR packs them together.
pub mod arm_reg {
    use super::RegisterId;
    pub const R0: RegisterId = 0;
    pub const R1: RegisterId = 1;
    pub const R2: RegisterId = 2;
    pub const R3: RegisterId = 3;
    pub const R4: RegisterId = 4;
    pub const R5: RegisterId = 5;
    pub const R6: RegisterId = 6;
    pub const R7: RegisterId = 7;
    pub const R8: RegisterId = 8;
    pub const R9: RegisterId = 9;
    pub const R10: RegisterId = 10;
    pub const R11: RegisterId = 11;
    pub const R12: RegisterId = 12;
    pub const SP: RegisterId = 13;
    pub const LR: RegisterId = 14;
    pub const PC: RegisterId = 15;
    pub const XPSR: RegisterId = 16;
    pub const MSP: RegisterId = 17;
    pub const PSP: RegisterId = 18;
    pub const PRIMASK: RegisterId = 19;
    pub const BASEPRI: RegisterId = 20;
    pub const FAULTMASK: RegisterId = 21;
    pub const CONTROL: RegisterId = 22;

    // Armv8-M Security Extension.
    pub const MSP_NS: RegisterId = 24;
    pub const PSP_NS: RegisterId = 25;
    pub const MSP_S: RegisterId = 26;
    pub const PSP_S: RegisterId = 27;
    pub const MSPLIM_S: RegisterId = 28;
    pub const PSPLIM_S: RegisterId = 29;
    pub const MSPLIM_NS: RegisterId = 30;
    pub const PSPLIM_NS: RegisterId = 31;
    pub const PRIMASK_S: RegisterId = 0x80;
    pub const BASEPRI_S: RegisterId = 0x81;
    pub const FAULTMASK_S: RegisterId = 0x82;
    pub const CONTROL_S: RegisterId = 0x83;
    pub const PRIMASK_NS: RegisterId = 0x84;
    pub const BASEPRI_NS: RegisterId = 0x85;
    pub const FAULTMASK_NS: RegisterId = 0x86;
    pub const CONTROL_NS: RegisterId = 0x87;

    pub const FPSCR: RegisterId = 0x21;
    /// S registers are contiguous, indexed by adding the register number.
    pub const S0: RegisterId = 0x40;
    pub const S31: RegisterId = 0x5f;
}

/// A session owns the stop state. The machine supplies architectural boundaries.
pub trait DebugMachine {
    fn hardware_breakpoint(&mut self, _core: u8, _raw: u32) {}
    fn cores(&self) -> u8 {
        1
    }
    fn active(&self, c: u8) -> bool {
        c < self.cores()
    }
    fn now(&self) -> Tick;
    fn reg(&self, c: u8, r: u16) -> Option<u32>;
    fn put(&mut self, c: u8, r: u16, v: u32) -> bool;
    fn read(&self, a: u32, b: &mut [u8]) -> usize;
    fn patch(&mut self, a: u32, b: &[u8]) -> usize;
    fn execute(&mut self, c: u8) -> Result<(), String>;
    fn finish(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// A write that also triggers read comparators at the same address.
    fn read_modify_write(&self, _c: u8, _raw: u32) -> bool {
        false
    }
    fn access(&self, _c: u8, _raw: u32) -> Option<(u32, u32, bool)> {
        None
    }
}
