//! Axiomatic property-based instruction spec framework (Phase S, §13.7).
//!
//! This module provides the IR (intermediate representation) for describing
//! CPU instruction semantics as a list of properties. The IR is ISA-neutral
//! and used by the proptest-based runner in `essiun-testkit::properties`.
//!
//! # Design goals (from DESIGN.md §13.7)
//!
//! - **Pure function discipline**: all callbacks are `fn` pointer types
//!   (not `Box<dyn Fn>`), so environment capture is rejected at the type
//!   level. Non-capturing closures coerce to `fn` pointers and are allowed
//!   as a data form.
//! - **`const` / `static` placement**: `InstructionSpec` values live in
//!   rodata. Runtime `Vec` construction is banned by code review.
//! - **Execute path unchanged**: `InstructionSpec` never calls through
//!   traits into `execute_one` / `execute` directly. SoC-side adapters
//!   wrap the real execute function and pass it as an `ExecuteFn<S>`.
//! - **ISA-neutral `S`**: `S` is the SoC's CPU state type (e.g.,
//!   `rp2040::cpu::state::CpuState`, `atmega328p::cpu::state::AvrCpuState`).
//!   Each SoC builds its own `InstructionSpec<S>` values; runners are
//!   instantiated per SoC.
//!
//! # Phase S-0 status
//!
//! Paper-design only. The IR type shapes and SoC-facing hand-coded specs
//! (e.g., `soc/rp2040/src/isa_spec.rs`) are the deliverable. The
//! proptest runner (`testkit::properties::run`) and `spec_validator`
//! return `unimplemented!()` and are S-1 deliverables.
//!
//! # Example skeleton (see `soc/rp2040/src/isa_spec.rs` for live code)
//!
//! ```ignore
//! use essiun_core::isa_spec::{Encoding, InstructionSpec, OperandDef, Property};
//! use essiun_rp2040::cpu::state::CpuState;
//!
//! pub const ADDS_REG3: InstructionSpec<CpuState> = InstructionSpec {
//!     name: "ADDS (register, 3-operand)",
//!     encoding: Encoding { base: 0x1800, width: 2, operand_fields: &[...] },
//!     operands: &[/* Rd, Rn, Rm */],
//!     setup: setup_adds_reg3,
//!     execute: execute_adds_reg3,
//!     properties: &[/* result, N, Z, C, V */],
//! };
//! ```

use core::fmt;
use std::borrow::Cow;

// ---------------------------------------------------------------------------
// Encoding descriptor
// ---------------------------------------------------------------------------

/// Instruction encoding metadata.
///
/// Used by the runner's proptest generator to produce random but
/// well-formed instruction words, and by [`spec_validator`] to sanity-check
/// that operand field widths match [`OperandDef`] counts.
#[derive(Debug)]
pub struct Encoding {
    /// Base opcode bits (all non-operand fields set, operand fields cleared).
    ///
    /// Represented as `u32` to accommodate both Thumb-16 (16-bit wide),
    /// Thumb-2 (32-bit wide), and AVR (16/32-bit wide). For 16-bit
    /// instructions only the low 16 bits are meaningful.
    pub base: u32,
    /// Instruction width in bytes (2 for Thumb-16 / AVR short,
    /// 4 for Thumb-2 / AVR long).
    pub width: u8,
    /// Operand bit-field descriptors. Order must match [`InstructionSpec::operands`].
    pub operand_fields: &'static [OperandField],
}

/// A single operand bit-field within the instruction encoding.
///
/// The logical operand value is assembled from one or more [`BitRange`]
/// slices. For contiguous operands (most Thumb-16 / Thumb-2 cases), `bits`
/// has one element. For split operands such as AVR ADD's second register
/// (bit 9 holds `r[4]`, bits `[3:0]` hold `r[3:0]`), multiple elements are
/// used, ordered **MSB-first** in the logical operand.
#[derive(Debug)]
pub struct OperandField {
    /// Field name (for diagnostics). Must match the corresponding
    /// [`OperandDef::name`].
    pub name: &'static str,
    /// Contiguous bit ranges making up this logical operand, MSB-first.
    pub bits: &'static [BitRange],
}

/// A contiguous range of bits within an instruction encoding.
#[derive(Debug)]
pub struct BitRange {
    /// Bit position (0 = LSB) of the range within the full `u32` encoding.
    pub lsb: u8,
    /// Range width in bits.
    pub width: u8,
}

// ---------------------------------------------------------------------------
// Operand descriptor
// ---------------------------------------------------------------------------

/// Semantic description of an operand (drives the proptest generator).
#[derive(Debug)]
pub struct OperandDef {
    /// Operand name (for diagnostics). Must match the corresponding
    /// [`OperandField::name`].
    pub name: &'static str,
    /// Semantic kind (drives domain constraints).
    pub kind: OperandKind,
}

/// Kind of operand, with domain constraints for the generator.
#[derive(Debug)]
pub enum OperandKind {
    /// General-purpose register index, constrained to `[0, max]`.
    Register { max: u8 },
    /// General-purpose register index in `[0, max]` **excluding** the
    /// registers whose bits are set in `excluded_mask` (bit n = Rn).
    /// Models non-contiguous architectural domains, e.g. ARM T32
    /// "{R0..R12, LR}" (SP/PC excluded) = `{ max: 14, excluded_mask:
    /// 1 << 13 }`, or AVR's pointer-aliasing exclusions (R30/R31 = Z).
    /// Both the matcher's domain check and the proptest generator
    /// honour the exclusion.
    RegisterExcluding { max: u8, excluded_mask: u32 },
    /// Immediate value, constrained to `[min, max]`.
    Immediate { min: u64, max: u64 },
    /// Flag bit (0 or 1). Stored as `u64` in the runtime operand vector.
    Flag,
}

// ---------------------------------------------------------------------------
// Callback function pointer types
// ---------------------------------------------------------------------------

/// Setup callback: writes pre-state needed for the property check.
///
/// Called with a mutable reference to CPU state, the MockBus (for
/// pre-loading memory contents used by load instructions or AVR flash
/// adapters), and the operand values generated by the proptest strategy.
/// `operands[i]` corresponds to `InstructionSpec::operands[i]`.
///
/// The runner invokes `setup` **after** it has already placed the encoded
/// instruction word at `state.pc` via `bus.load(...)`, so `setup` is
/// responsible only for initializing pre-state register/memory values.
///
/// **Discipline**: MUST be a `fn` pointer (top-level function or
/// non-capturing closure coerced to `fn`). Capturing closures are rejected
/// at the type level because `fn` pointer types forbid environment capture.
pub type SetupFn<S> = fn(state: &mut S, bus: &mut crate::bus::MockBus, operands: &[u64]);

/// Execute callback: runs the real CPU execute function on `state`.
///
/// SoC-side adapters provide this. The runner uses it to drive the execute
/// path while keeping [`InstructionSpec`] ISA-neutral.
///
/// The `MockBus` parameter unifies the bus ctx model for Layer 1 (see
/// DESIGN.md §13.7 "Bus 抽象化と execute 規約差"). SoC adapters construct
/// their SoC-specific bus context (`MasterId::Cpu0`, `AvrBusCtx`, `()`)
/// internally when calling into the real `execute_one` / `execute`.
/// Bus-context-dependent instructions (SIO, ArbitratedBus-specific cases)
/// are excluded from Layer 1 and validated elsewhere.
pub type ExecuteFn<S> = fn(state: &mut S, bus: &mut crate::bus::MockBus);

/// Property check callback: verifies a single semantic invariant of the
/// instruction.
///
/// Takes a pre-state snapshot (cloned by the runner *before* calling
/// `execute`), the post-state (after execute), and the operand values
/// used to generate the instruction. Returns `Ok(())` if the property
/// holds; `Err(PropFailure)` with a static-string reason otherwise.
///
/// **Discipline**: MUST be a `fn` pointer. See [`SetupFn`] for rationale.
pub type PropertyCheckFn<S> = fn(pre: &S, post: &S, operands: &[u64]) -> Result<(), PropFailure>;

/// Bus-observing property check callback (Phase S-2 Step 15).
///
/// Like [`PropertyCheckFn`], but additionally receives a reference to the
/// post-execute [`MockBus`] so the property can inspect memory state. Used
/// by store instruction specs (STR, STRB, STRH) to verify that the correct
/// value was written at the correct address.
///
/// The post-bus is the same `MockBus` that `execute` wrote into — **not** a
/// snapshot. It is passed as a shared reference so bus-observing properties
/// cannot mutate it. Pre-bus is not provided because the pre-state is
/// deterministic from the operand values and setup convention; if a future
/// property needs to compare pre- and post-bus, the runner can be extended
/// to clone the bus before execute.
///
/// **Discipline**: MUST be a `fn` pointer. See [`SetupFn`] for rationale.
pub type BusPropertyCheckFn<S> = fn(
    pre: &S,
    post: &S,
    post_bus: &crate::bus::MockBus,
    operands: &[u64],
) -> Result<(), PropFailure>;

/// A bus-observing property of an instruction.
///
/// Structurally identical to [`Property`] but with a wider check signature
/// that includes the post-execute [`MockBus`]. This is a **sidecar** type:
/// it is NOT embedded in [`InstructionSpec`] (which would require updating
/// all existing specs). Instead, the runner's [`run_with_bus`] function
/// accepts an extra `&[BusProperty<S>]` slice alongside the spec.
pub struct BusProperty<S: 'static> {
    /// Human-readable property name (for diagnostics).
    pub name: &'static str,
    /// Bus-observing check function.
    pub check: BusPropertyCheckFn<S>,
}

impl<S> fmt::Debug for BusProperty<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BusProperty")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// Property and InstructionSpec
// ---------------------------------------------------------------------------

/// Typed property check variants.
///
/// Each variant captures a common structural pattern so the runner can
/// evaluate it with proper diagnostics (e.g., "expected r3 = 0x42, got 0x41")
/// instead of relying on opaque fn-pointer error messages.
///
/// `Custom` provides backward compatibility for properties that don't fit
/// the common patterns (bus-observing, aliasing guards, etc.).
///
/// **fn pointer discipline preserved**: `expected` callbacks in `RegEq`
/// and `FlagEq` are still `fn` pointers (not closures), keeping all data
/// in rodata.
pub enum PropertyCheck<S: 'static> {
    /// Fallback: existing fn pointer signature.
    Custom(PropertyCheckFn<S>),

    /// `post.gpr(operands[reg_op]) == expected(pre, operands)`
    RegEq {
        reg_op: usize,
        expected: fn(&S, &[u64]) -> u64,
    },

    /// `post.gpr(operands[reg_op]) == pre.gpr(operands[reg_op])`
    RegUnchanged { reg_op: usize },

    /// `post.flag(flag_id) == expected(pre, operands)`
    FlagEq {
        flag: u8,
        expected: fn(&S, &[u64]) -> bool,
    },

    /// `post.flag(flag_id) == pre.flag(flag_id)`
    FlagUnchanged(u8),

    /// `post.pc_byte_addr() == pre.pc_byte_addr() + bytes`
    PcAdvanceBytes(u64),
}

impl<S: CpuSnapshot> PropertyCheck<S> {
    /// Evaluate this property check against a pre/post state pair.
    ///
    /// Returns `Ok(())` if the property holds; `Err(PropFailure)` with a
    /// diagnostic message otherwise. Used by the runner and external
    /// test harnesses (e.g., three-way tests).
    pub fn eval(&self, pre: &S, post: &S, operands: &[u64]) -> Result<(), PropFailure> {
        match self {
            PropertyCheck::Custom(f) => f(pre, post, operands),
            PropertyCheck::RegEq { reg_op, expected } => {
                let rd = operands[*reg_op] as usize;
                let exp = expected(pre, operands);
                match post.gpr(rd) {
                    Some(act) if act == exp => Ok(()),
                    Some(act) => Err(PropFailure::new_owned(format!(
                        "register r{rd} mismatch: expected {exp:#010x}, got {act:#010x}"
                    ))),
                    None => Err(PropFailure::new_owned(format!("unknown gpr index {rd}"))),
                }
            }
            PropertyCheck::RegUnchanged { reg_op } => {
                let rd = operands[*reg_op] as usize;
                match (pre.gpr(rd), post.gpr(rd)) {
                    (Some(pre_val), Some(post_val)) if pre_val == post_val => Ok(()),
                    (Some(pre_val), Some(post_val)) => Err(PropFailure::new_owned(format!(
                        "register r{rd} changed: was {pre_val:#010x}, now {post_val:#010x}"
                    ))),
                    _ => Err(PropFailure::new_owned(format!("unknown gpr index {rd}"))),
                }
            }
            PropertyCheck::FlagEq { flag, expected } => {
                let exp = expected(pre, operands);
                match post.flag(*flag) {
                    Some(act) if act == exp => Ok(()),
                    Some(act) => Err(PropFailure::new_owned(format!(
                        "flag {flag} mismatch: expected {exp}, got {act}"
                    ))),
                    None => Err(PropFailure::new_owned(format!("unknown flag id {flag}"))),
                }
            }
            PropertyCheck::FlagUnchanged(flag) => match (pre.flag(*flag), post.flag(*flag)) {
                (Some(pre_val), Some(post_val)) if pre_val == post_val => Ok(()),
                (Some(pre_val), Some(post_val)) => Err(PropFailure::new_owned(format!(
                    "flag {flag} changed: was {pre_val}, now {post_val}"
                ))),
                _ => Err(PropFailure::new_owned(format!("unknown flag id {flag}"))),
            },
            PropertyCheck::PcAdvanceBytes(bytes) => {
                let pre_pc = pre.pc_byte_addr();
                let post_pc = post.pc_byte_addr();
                if post_pc == pre_pc.wrapping_add(*bytes) {
                    Ok(())
                } else {
                    Err(PropFailure::new_owned(format!(
                        "PC advance: expected +{bytes} (pre={pre_pc:#010x}), got post={post_pc:#010x}"
                    )))
                }
            }
        }
    }
}

impl<S> fmt::Debug for PropertyCheck<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Custom(_) => write!(f, "Custom(fn)"),
            Self::RegEq { reg_op, .. } => write!(f, "RegEq {{ reg_op: {reg_op} }}"),
            Self::RegUnchanged { reg_op } => write!(f, "RegUnchanged {{ reg_op: {reg_op} }}"),
            Self::FlagEq { flag, .. } => write!(f, "FlagEq {{ flag: {flag} }}"),
            Self::FlagUnchanged(flag) => write!(f, "FlagUnchanged({flag})"),
            Self::PcAdvanceBytes(b) => write!(f, "PcAdvanceBytes({b})"),
        }
    }
}

/// A single property of an instruction.
///
/// Each property is a human-readable invariant (e.g., "result == a.wrapping_add(b)",
/// "N flag reflects result bit 31"). The runner evaluates all properties of
/// a spec for each random operand combination; a failed property produces a
/// minimized counter-example.
pub struct Property<S: 'static> {
    /// Human-readable property name (for diagnostics and reproducibility).
    pub name: &'static str,
    /// Check variant (typed or custom fn pointer).
    pub check: PropertyCheck<S>,
}

impl<S> fmt::Debug for Property<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Property")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Complete instruction specification.
///
/// SoC side constructs this as a `const` value so all data lives in rodata.
/// The runner consumes `&'static InstructionSpec<S>` references.
///
/// # Operand layout: encoded vs environment
///
/// `operands` contains **two contiguous groups**:
/// 1. The **encoded operands**: leading `encoding.operand_fields.len()`
///    entries. Runner places each value into the instruction word at the
///    corresponding `OperandField` position.
/// 2. The **environment operands**: trailing entries (if any). Runner
///    generates them but does not put them in the instruction word;
///    `setup` consumes them to initialize pre-state register contents,
///    memory regions, or carry-in flags.
///
/// Example: ADDS Rd, Rn, Rm (Thumb-16) has 3 encoded operands
/// (Rd/Rn/Rm register indices) and 2 environment operands (initial
/// values of Rn and Rm), for `operands.len() == 5` and
/// `encoding.operand_fields.len() == 3`.
///
/// # Invariants (checked by [`spec_validator::validate`])
///
/// - `encoding.operand_fields.len() <= operands.len()`
/// - For `i` in `0..encoding.operand_fields.len()`:
///   `operands[i].name == encoding.operand_fields[i].name`
/// - For each [`OperandField`] with ranges `[(lsb_0, width_0), ...]`, every
///   `lsb_k + width_k <= 8 * encoding.width` and the ranges do not overlap
/// - For `OperandKind::Register { max }` (encoded), `max < (1 << total_width)`
///   where `total_width` is the sum of the corresponding field's range widths
pub struct InstructionSpec<S: 'static> {
    /// Human-readable instruction name (e.g., "ADDS (register, 3-operand)").
    pub name: &'static str,
    /// Binary encoding descriptor.
    pub encoding: Encoding,
    /// Operand domain descriptors (parallel to `encoding.operand_fields`).
    pub operands: &'static [OperandDef],
    /// Pre-state setup callback.
    pub setup: SetupFn<S>,
    /// Execute callback (wraps the real execute function on the SoC side).
    pub execute: ExecuteFn<S>,
    /// Property list. Each property is checked against the same post-state.
    pub properties: &'static [Property<S>],
}

impl<S> fmt::Debug for InstructionSpec<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstructionSpec")
            .field("name", &self.name)
            .field("encoding", &self.encoding)
            .field("operands", &self.operands)
            .field("properties", &self.properties)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// Property failure
// ---------------------------------------------------------------------------

/// Property check failure detail.
///
/// Kept allocation-free in the common (fn-pointer) path: the `message`
/// is typically a static string identifying the property. Typed
/// `PropertyCheck` variants may produce owned diagnostic strings with
/// expected/actual values, so the message is a `Cow<'static, str>`.
#[derive(Debug, Clone)]
pub struct PropFailure {
    /// Short description (e.g., "result mismatch", "N flag mismatch").
    pub message: Cow<'static, str>,
}

impl PropFailure {
    pub const fn new(message: &'static str) -> Self {
        Self {
            message: Cow::Borrowed(message),
        }
    }

    pub fn new_owned(message: String) -> Self {
        Self {
            message: Cow::Owned(message),
        }
    }
}

impl fmt::Display for PropFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

// ---------------------------------------------------------------------------
// CpuSnapshot trait (runner-only, NEVER used in execute path)
// ---------------------------------------------------------------------------

/// Read-only snapshot interface for CPU state, used by the runner for
/// [`PropertyCheck`] evaluation and diagnostic output.
///
/// **Never used in the hot execute path**: SoC execute functions take
/// `&mut CpuState` / `&mut AvrCpuState` directly and are unchanged.
///
/// The trait is NOT bound on `InstructionSpec<S>` — only on the runner's
/// function signatures (`run_with`, `run_with_bus`). This keeps
/// `InstructionSpec<S>` free of trait constraints for `const` placement.
///
/// SoC-side implementations (`impl CpuSnapshot for CpuState`,
/// `impl CpuSnapshot for AvrTestState`) live in their respective SoC crates.
pub trait CpuSnapshot {
    /// Returns the program counter as a **byte address**.
    ///
    /// For ISAs where PC is a word address (e.g., AVR), implementations
    /// must convert: `self.pc * 2` for AVR's 16-bit word addressing.
    fn pc_byte_addr(&self) -> u64;

    /// Returns a general-purpose register by index. `None` if the index is
    /// out of range for the ISA (e.g., index 13 on Cortex-M0+ which only
    /// has R0-R12 as GPRs with SP/LR/PC separate).
    fn gpr(&self, index: usize) -> Option<u64>;

    /// Returns a flag by ISA-defined ID. `None` if the flag ID is not
    /// recognized. Flag IDs are ISA-specific constants (e.g., RP2040
    /// `FLAG_N=0..FLAG_V=3`, AVR `SREG_C=0..SREG_I=7`).
    fn flag(&self, id: u8) -> Option<bool>;
}

// ---------------------------------------------------------------------------
// Phase S-0 deliverable B: MockBus-fixed runner — excluded instruction list
// ---------------------------------------------------------------------------

/// Instructions that are **excluded** from Layer 1 MockBus-fixed testing.
///
/// Phase S-0 deliverable B (DESIGN.md §13.7 / §17 B): the Layer 1 runner
/// uses [`MockBus`](crate::bus::MockBus) with the blanket
/// `impl<Ctx> BusAccessor<Ctx> for MockBus`. MockBus provides a flat
/// byte-addressed RAM region `[base_address, base_address + size)`
/// configured by the runner; accesses outside this window return
/// `BusError::Unmapped`. This is sufficient for any instruction whose
/// observable effect is confined to register state + the RAM window
/// the runner allocates, but insufficient for instructions that depend
/// on specific bus semantics (peripherals, SIO, flash-as-data, etc.).
/// These are listed here and tested via other mechanisms (peripheral
/// contract tests, firmware integration tests, existing handwritten PBT
/// in `cpu_pbt.rs`).
///
/// # RP2040 (Cortex-M0+)
///
/// ## Exclusion A: SIO-dependent instructions
///
/// SIO (0xD000_0000) is decoded **outside** the bus fabric in
/// `soc/rp2040/src/bus/mod.rs` based on `MasterId` (Cpu0 vs Cpu1).
/// MockBus does not distinguish cores. Excluded:
///
/// - Any load/store targeting `0xD000_0000..0xD000_02FF` (SIO register space):
///   `LDR`, `LDRH`, `LDRB`, `STR`, `STRH`, `STRB`, `LDM`, `STM` when the
///   base register + offset lands in SIO.
/// - SIO-specific features that require cross-core or hardware state:
///     - CPU ID read (`0xD000_0000`): returns different values per core.
///     - Hardware divider (`0xD000_0060..0xD000_0078`): stateful across multiple
///       writes; tested in `cpu_pbt::hw_divider`.
///     - Core-to-core FIFO (`0xD000_0050..0xD000_0058`): cross-core state.
///     - Hardware spinlocks (`0xD000_0100..0xD000_017C`): global contention.
///
/// Layer 1 ADDS / UXTB / etc. do not touch memory, so they are safe.
/// Load/store instructions that target SRAM (`0x2000_0000..`) or flash
/// XIP (`0x1000_0000..`) remain eligible for Layer 1 provided the runner
/// configures MockBus with the matching base address and sufficient size.
///
/// ## Exclusion B: ArbitratedBus-specific timing
///
/// RP2040 has SRAM bank arbitration between CPU0, CPU1, and DMA. MockBus
/// does not track per-master access. Excluded:
///
/// - Multi-cycle load/store observation (for cycle-accurate tests only).
///   Layer 1 does not check cycle counts, so normal load/store is still fine.
/// - Back-to-back core0 + core1 same-bank contention. Handled by
///   `perf_regression::perf_dualcore_contention` and
///   `ArbitratedBus`-specific unit tests, not Layer 1.
///
/// ## Exclusion C: NVIC/exception-modifying instructions
///
/// Layer 1 is single-instruction, no exception entry/return. Excluded:
///
/// - `SVC` (supervisor call).
/// - `BX` / `POP { ..., PC }` when the target is an EXC_RETURN value.
/// - `MSR` / `MRS` touching PRIMASK / FAULTMASK / BASEPRI (Cortex-M33)
///   is allowed as pure register ops but not verified against NVIC state.
/// - `WFI` / `WFE` / `SEV` (power management; Layer 1 considers these
///   no-ops on state, not behavior).
///
/// # RP2350 (Cortex-M33)
///
/// All RP2040 exclusions apply. Additionally:
///
/// ## Exclusion D: DSP / SIMD instructions
///
/// Layer 1 verifies scalar Thumb-16 / Thumb-2 first. DSP / SIMD
/// (`SSAT`, `SSUB8`, `SMLAD`, etc.) deferred to S-4.
///
/// ## Exclusion E: Coprocessor (FPU / GPIOC / DCP / RCP)
///
/// Not in S-0..S-4 scope. See DESIGN.md §10.9 / R-4 phase.
///
/// ## Exclusion F: TrustZone / MPU-sensitive instructions
///
/// Deferred to R-5. Layer 1 runs in a single security state.
///
/// ## Exclusion K: IT-block-sensitive instructions (RP2350)
///
/// Cortex-M33 supports the If-Then (`IT` / `ITT` / `ITE` / `ITTT` / ...)
/// block which makes up to 4 following instructions conditional. The
/// `itstate` field in `CpuState` determines whether an encoded
/// conditional instruction executes or is NOP-substituted.
///
/// Layer 1 runs each `InstructionSpec<S>` in isolation with
/// `itstate = 0` (IT block inactive). Excluded:
///
/// - `IT` / `ITT` / `ITE` / `ITTT` / `ITTE` / `ITET` / `ITTTE` / ... (all
///   `IT{x,y,z}` variants) — these *set* `itstate` and are only
///   meaningful in sequence with their conditional block.
/// - Any conditional form of another instruction where `itstate != 0`
///   would normally predicate it. Layer 1 tests instructions in their
///   unconditional encoding only.
///
/// The runner initializes `state.reg.it_state = 0` before each iteration
/// to enforce this. IT-block compositional semantics are covered by
/// firmware integration tests and RP2350 existing unit tests, not
/// Layer 1.
///
/// # ATmega328P (AVR)
///
/// ## Exclusion G: I/O-touching instructions (IN / OUT / SBI / CBI / SBIC / SBIS)
///
/// These target I/O register space, which in real silicon has
/// peripheral side effects (UART TX, GPIO toggle, timer control).
/// MockBus on the AVR side would need to pretend to be a peripheral,
/// which is out of scope for Layer 1. Peripheral contract tests cover
/// these. Excluded:
///
/// - `IN Rd, A`, `OUT A, Rr`, `SBI A, b`, `CBI A, b`, `SBIC A, b`, `SBIS A, b`.
///
/// ## Exclusion H: Data-memory instructions that touch peripherals
///
/// AVR `LD` / `ST` with address in `0x0020..=0x00FF` (I/O space) or
/// `0x0100..` (extended I/O / peripheral SFRs) are excluded for the
/// same reason. Layer 1 AVR specs restrict addresses to SRAM
/// (`0x0100..=0x08FF` on ATmega328P, excluding the low I/O overlay).
///
/// ## Exclusion I: LPM (Load Program Memory)
///
/// LPM reads from flash memory via the Z pointer. Layer 1 uses the
/// small `AvrTestState.flash: [u8; 16]` buffer, which is sufficient for
/// the instruction fetch itself but not for LPM semantics where Z
/// points into a separate data-side flash window. Deferred to S-2 or
/// covered by `cpu_pbt::lpm` manually.
///
/// ## Exclusion J: Interrupt-modifying instructions
///
/// - `SEI` / `CLI` modify the global interrupt enable flag. Verified
///   as pure SREG.I manipulation only (no actual interrupt delivery).
/// - `RETI` requires an exception stack frame. Deferred.
///
/// # Summary
///
/// Layer 1 covers **pure ALU, shift, compare, move, branch (to immediate),
/// and SRAM load/store** instructions across all three ISAs. Anything
/// that interacts with SIO, peripherals, flash-as-data, interrupts, or
/// multi-core state is excluded and tested elsewhere. This scope is
/// approximately 70% of each ISA's instruction count and corresponds to
/// the existing `cpu_pbt.rs` coverage.
pub mod excluded_instructions {}

// ---------------------------------------------------------------------------
// Submodules
// ---------------------------------------------------------------------------

pub mod bv;
pub mod matcher;
pub mod spec_validator;
pub mod thumb;
