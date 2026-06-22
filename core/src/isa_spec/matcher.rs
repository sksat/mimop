//! Instruction encoding matcher derived from `InstructionSpec` data.
//!
//! Phase S-2 "level 1" auto-decoder: build an encoding-only mapping from
//! a raw instruction word to the matching `InstructionSpec`, using only
//! the spec's `encoding` and (optionally) a side-car `match_guard`
//! predicate over the extracted operand values.
//!
//! Scope (intentionally narrow):
//! - We only do *matching* and *operand extraction* — not dispatch,
//!   not execution. The hand-written `decode.rs` stays as the canonical
//!   semantics path; the matcher exists to *validate* that the spec set
//!   partitions encoding space consistently with the decoder.
//!
//! Why `MatchEntry<S>` instead of adding a field to `InstructionSpec`:
//! - 400+ existing specs would need migration if we changed the struct.
//! - `match_guard` is metadata only relevant to matcher consumers; it
//!   does not change runtime execution or proptest behaviour.
//!
//! ```ignore
//! use essiun_core::isa_spec::matcher::{match_entry, MatchEntry, match_word, validate_match_set};
//!
//! const SPECS: &[MatchEntry<CpuState>] = &[
//!     match_entry(&LSL_W_IMM),
//!     match_entry(&MOV_W),                  // base-shape conflict with LSL_W_IMM
//!     // …
//! ];
//!
//! let errors = validate_match_set(SPECS);
//! assert!(errors.is_empty(), "{:?}", errors);
//!
//! if let Some(matched) = match_word(0x0010_EA4F, SPECS) { … }
//! ```

use crate::isa_spec::spec_validator::{self, ValidationError};
use crate::isa_spec::{BitRange, InstructionSpec, OperandDef, OperandField, OperandKind};

/// Acceptance predicate over extracted operand values.
///
/// The matcher first checks `(word & spec.mask) == spec.pattern`, then —
/// if the spec has a `match_guard` — calls it with the operand values
/// extracted from the encoding. The guard returns `true` to accept the
/// match and `false` to reject (the matcher then continues searching).
///
/// Used to disambiguate specs that share a base + field layout but
/// partition encoding space by operand domain (e.g., `CMP_IMM_W` with
/// `imm12: 0..=0x3FF` vs `CMP_IMM_W_ROT` with `imm12: 0x400..=0xFFF`).
pub type MatchGuardFn = fn(operands: &[u64]) -> bool;

/// Typed reason explaining why the spec matcher does not fully cover
/// the decoder's encoding acceptance — i.e. why some words are
/// decoder-only and that is intentional, not a regression.
///
/// Recorded as sidecar annotations on [`MatchEntry`] (for specs that
/// narrow coverage on purpose) and consumed by the CI decoder/spec gap
/// snapshot to distinguish "explained gap" from "regression".
///
/// Why an enum instead of free-form strings:
/// - exhaustive matching catches new variants at compile time
/// - structured fields (e.g. operand name) survive grep/refactor
/// - downstream consumers (exporter, generator) can pattern-match
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageGapReason {
    /// The instruction's semantics are not yet implemented (or won't
    /// be — supervisor / debug ops). The matcher does not include a
    /// spec for this `InsnKind`.
    ExecuteUnimplemented,
    /// The spec's `OperandKind::Register { max }` for `operand` is
    /// strictly less than the value the encoding field could hold
    /// (e.g. ARM high registers 13/14/15 excluded; AVR R30/R31 = Z
    /// excluded for LPM Rd, Z+). The decoder accepts those words but
    /// the matcher rejects them.
    RegisterDomainNarrowing { operand: &'static str },
    /// The spec's `OperandKind::Immediate { min, max }` for `operand`
    /// is strictly narrower than what the encoding field could hold
    /// (e.g. AVR OUT excludes I/O addresses 0..=15 and 61..=63 to
    /// avoid PINx/SPL/SPH/SREG side effects). The decoder accepts
    /// those words but the matcher rejects them.
    ImmediateRangeNarrowing { operand: &'static str },
    /// The spec's seed for `operand` is constrained so the runtime
    /// branches to a Thumb-aligned, in-range address. Encodings whose
    /// register pre-state would violate the seed sit outside the
    /// spec's coverage.
    SeededThumbTarget { operand: &'static str },
    /// The spec excludes the empty-register-list edge case (single
    /// 0-bit `register_list`). The decoder still decodes it; the spec
    /// pretends it does not exist for property-test purposes.
    EmptyRegisterListExcluded,
    /// The hand-written decoder is permissive on a reserved encoding
    /// bit that the ISA reference fixes to 0 (e.g. AVR's BLD/BST/
    /// BSET/BCLR/SBRC/SBRS where the decoder masks ignore reserved
    /// bits, so the matcher's stricter spec rejects encodings the
    /// decoder accepts). The fix is decoder-side; the spec is correct.
    DecoderPermissive { reserved_bit: u8 },
    /// The matching spec hasn't been ported into this SoC's
    /// `isa_spec` module yet. Distinct from `ExecuteUnimplemented`:
    /// this is "we plan to port this from the canonical spec set,
    /// just haven't done so yet". Common on RP2350 (the Thumb-16
    /// inheritance from M0+ is being ported incrementally) and AVR
    /// (parts of the cpu_pbt.rs hand-written PBT have not yet been
    /// reformulated as `InstructionSpec`s).
    SpecPortingPending,
}

/// A spec paired with optional matcher metadata.
///
/// Construct via [`match_entry`] for guard-less specs or [`match_entry_with_guard`]
/// for specs that share encoding shape with siblings. Use the
/// `_annotated` variants to attach [`CoverageGapReason`] sidecar metadata
/// (consumed by the CI decoder/spec snapshot test).
///
/// `Copy` is intentional: every field is a `'static` reference or fn
/// pointer, and consumers flatten per-family entry slices into a single
/// match set (see the SoC-side `*_MATCH_ENTRIES` consts).
pub struct MatchEntry<S: 'static> {
    pub spec: &'static InstructionSpec<S>,
    pub guard: Option<MatchGuardFn>,
    pub annotations: &'static [CoverageGapReason],
    /// Precomputed `EncodingMaskPattern` for this entry's spec.
    ///
    /// Filled at construction time inside the `match_entry*` const-fn
    /// constructors, so a `pub const ENTRIES: &[MatchEntry<S>] = &[
    /// match_entry(&FOO), ... ]` literal materialises the mask/pattern
    /// at compile time — no per-call `from_encoding` needed.
    ///
    /// `prepare_matcher` reads this directly; `match_word` (the
    /// non-prepared scan, only used for ad-hoc lookups) still falls
    /// back to a recompute for symmetry with code paths that don't go
    /// through a `MatchEntry`.
    pub mask_pattern: EncodingMaskPattern,
}

// Manual impls instead of `#[derive(Clone, Copy)]`: the derive would add
// an `S: Copy` bound, but `S` only appears behind `&'static` references
// here — every field is itself `Copy` for any `S`.
impl<S: 'static> Clone for MatchEntry<S> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<S: 'static> Copy for MatchEntry<S> {}

/// Construct a `MatchEntry` with no encoding guard.
pub const fn match_entry<S: 'static>(spec: &'static InstructionSpec<S>) -> MatchEntry<S> {
    MatchEntry {
        spec,
        guard: None,
        annotations: &[],
        mask_pattern: EncodingMaskPattern::from_encoding(&spec.encoding),
    }
}

/// Construct a `MatchEntry` with an encoding-acceptance guard.
pub const fn match_entry_with_guard<S: 'static>(
    spec: &'static InstructionSpec<S>,
    guard: MatchGuardFn,
) -> MatchEntry<S> {
    MatchEntry {
        spec,
        guard: Some(guard),
        annotations: &[],
        mask_pattern: EncodingMaskPattern::from_encoding(&spec.encoding),
    }
}

/// Construct a `MatchEntry` with sidecar annotations explaining why
/// it intentionally narrows the decoder's coverage.
pub const fn match_entry_annotated<S: 'static>(
    spec: &'static InstructionSpec<S>,
    annotations: &'static [CoverageGapReason],
) -> MatchEntry<S> {
    MatchEntry {
        spec,
        guard: None,
        annotations,
        mask_pattern: EncodingMaskPattern::from_encoding(&spec.encoding),
    }
}

/// Construct a `MatchEntry` with both an encoding guard and sidecar
/// annotations.
pub const fn match_entry_with_guard_annotated<S: 'static>(
    spec: &'static InstructionSpec<S>,
    guard: MatchGuardFn,
    annotations: &'static [CoverageGapReason],
) -> MatchEntry<S> {
    MatchEntry {
        spec,
        guard: Some(guard),
        annotations,
        mask_pattern: EncodingMaskPattern::from_encoding(&spec.encoding),
    }
}

/// Result of a successful encoding match.
pub struct MatchResult<'a, S: 'static> {
    pub spec: &'static InstructionSpec<S>,
    /// Operand values extracted from the encoded `word`, in
    /// `spec.encoding.operand_fields` order. Length equals the field count
    /// (env-only operands at indices >= encoded count are not produced
    /// here — those are runner-side concerns).
    pub operand_values: [u64; MAX_ENCODED_OPERANDS],
    pub operand_count: usize,
    pub _marker: core::marker::PhantomData<&'a ()>,
}

/// Maximum number of *encoded* operand fields any spec uses.
///
/// Set conservatively. If a future spec exceeds this, lift the cap or
/// switch the result to a small heap allocation.
pub const MAX_ENCODED_OPERANDS: usize = 8;

// ---------------------------------------------------------------------------
// Encoding mask / pattern derivation
// ---------------------------------------------------------------------------

/// Computed encoding mask and pattern for a spec.
///
/// Cached lazily by callers (the matcher recomputes per call for
/// simplicity; partition validators may memoize).
#[derive(Debug, Clone, Copy)]
pub struct EncodingMaskPattern {
    /// Total instruction width in bytes (2 or 4).
    pub width: u8,
    /// Bits that the matcher treats as fixed (= base bits the spec asserts).
    pub mask: u32,
    /// Required value when masked: `pattern == base & mask`.
    pub pattern: u32,
}

impl EncodingMaskPattern {
    /// Derive the matcher mask/pattern from an encoding descriptor.
    ///
    /// `mask` is the bit-complement of the union of all variable-operand
    /// bit ranges, intersected with the encoding's full-width mask
    /// (`(1u32 << (width*8)) - 1`, or `u32::MAX` for width=4).
    ///
    /// **Const-evaluable** (Phase S-4 (a)): callers may bind the result
    /// in a `pub const` next to the spec, so the matcher's per-spec
    /// mask/pattern is fixed at compile time instead of being recomputed
    /// on every `match_word` or `prepare_matcher` call. The body uses
    /// `while` rather than `for` loops to stay inside the const-fn
    /// subset (stable in Rust 1.83+; workspace MSRV is 1.90).
    pub const fn from_encoding(encoding: &crate::isa_spec::Encoding) -> Self {
        let total_bits = (encoding.width as u32) * 8;
        let width_mask: u32 = if total_bits >= 32 {
            u32::MAX
        } else {
            (1u32 << total_bits) - 1
        };

        let mut variable_bits: u32 = 0;
        let mut fi = 0;
        while fi < encoding.operand_fields.len() {
            let field = &encoding.operand_fields[fi];
            let mut ri = 0;
            while ri < field.bits.len() {
                variable_bits |= bit_range_mask(&field.bits[ri]);
                ri += 1;
            }
            fi += 1;
        }

        let mask = width_mask & !variable_bits;
        let pattern = encoding.base & mask;
        Self {
            width: encoding.width,
            mask,
            pattern,
        }
    }
}

#[inline]
const fn bit_range_mask(range: &BitRange) -> u32 {
    let lsb = range.lsb as u32;
    let width = range.width as u32;
    if width == 0 {
        return 0;
    }
    let span: u32 = if width >= 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    };
    span << lsb
}

// ---------------------------------------------------------------------------
// Operand extraction
// ---------------------------------------------------------------------------

/// Extract operand values from an encoded `word` per the spec's
/// `operand_fields`. Each field's bit ranges are concatenated MSB-first
/// (matching the assembler used by the proptest runner).
fn extract_operands(
    word: u32,
    operand_fields: &[OperandField],
    out: &mut [u64; MAX_ENCODED_OPERANDS],
) -> usize {
    let n = operand_fields.len().min(MAX_ENCODED_OPERANDS);
    for (i, field) in operand_fields.iter().take(n).enumerate() {
        let mut value: u64 = 0;
        // MSB-first concatenation: first range contributes the highest bits.
        for range in field.bits {
            let lsb = range.lsb as u32;
            let width = range.width as u32;
            let chunk_mask: u32 = if width >= 32 {
                u32::MAX
            } else {
                (1u32 << width) - 1
            };
            let chunk = (word >> lsb) & chunk_mask;
            value = (value << width) | (chunk as u64);
        }
        out[i] = value;
    }
    n
}

/// Check that each extracted operand value falls inside the `OperandKind`
/// domain declared on the spec.
///
/// This converts the existing generator metadata (`Register { max }`,
/// `Immediate { min, max }`) into an encoding-acceptance predicate, so
/// the matcher rejects encodings whose operand bits sit outside the
/// declared domain (e.g. `B_COND` excludes `cond=14/15`).
fn operand_values_in_domain(operands: &[OperandDef], values: &[u64]) -> bool {
    for (i, value) in values.iter().enumerate() {
        let Some(def) = operands.get(i) else {
            return false;
        };
        let ok = match def.kind {
            OperandKind::Register { max } => *value <= max as u64,
            OperandKind::RegisterExcluding { max, excluded_mask } => {
                // Values >= 32 cannot be expressed in the u32 mask (the
                // validator rejects max > 31); guard the shift so an
                // unvalidated spec cannot panic here.
                *value <= max as u64 && (*value >= 32 || (excluded_mask >> *value) & 1 == 0)
            }
            OperandKind::Immediate { min, max } => *value >= min && *value <= max,
            OperandKind::Flag => *value <= 1,
        };
        if !ok {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Matching
// ---------------------------------------------------------------------------

/// Match a single instruction word against a spec set.
///
/// Returns the most-specific spec whose mask/pattern accepts `word` and
/// whose `guard` (if any) accepts the extracted operand values.
///
/// "Most specific" = highest popcount of fixed-bit mask, tie-broken by
/// the order the spec appears in the slice (so ambiguities are caller-
/// detected via [`validate_match_set`] before matching).
pub fn match_word<'a, S: 'static>(
    word: u32,
    specs: &'a [MatchEntry<S>],
) -> Option<MatchResult<'a, S>> {
    let mut best: Option<(usize, u32, MatchResult<S>)> = None;

    for entry in specs {
        let mp = EncodingMaskPattern::from_encoding(&entry.spec.encoding);
        // Width gate: width=2 spec only matches if word fits in 16 bits;
        // width=4 spec uses the full 32-bit word.
        if mp.width == 2 && (word >> 16) != 0 {
            continue;
        }
        if (word & mp.mask) != mp.pattern {
            continue;
        }
        let mut operand_values = [0u64; MAX_ENCODED_OPERANDS];
        let operand_count = extract_operands(
            word,
            entry.spec.encoding.operand_fields,
            &mut operand_values,
        );

        // Operand-domain check derived from `OperandKind` range constraints.
        // This catches cases like `B_COND` where `cond` is in 0..=13 (UDF/SVC
        // excluded) without requiring an explicit `match_guard`.
        if !operand_values_in_domain(entry.spec.operands, &operand_values[..operand_count]) {
            continue;
        }

        if let Some(guard) = entry.guard
            && !guard(&operand_values[..operand_count])
        {
            continue;
        }

        let specificity = mp.mask.count_ones();

        let candidate = MatchResult {
            spec: entry.spec,
            operand_values,
            operand_count,
            _marker: core::marker::PhantomData,
        };

        match &best {
            None => best = Some((0, specificity, candidate)),
            Some((_, best_spec, _)) => {
                if specificity > *best_spec {
                    best = Some((0, specificity, candidate));
                }
            }
        }
    }

    best.map(|(_, _, res)| res)
}

// ---------------------------------------------------------------------------
// Prepared matcher (exhaustive-sweep acceleration)
// ---------------------------------------------------------------------------
//
// `match_word` recomputes `EncodingMaskPattern::from_encoding` for every
// spec on every call. That's fine for the 16-bit sweep (65k words) but
// far too slow for the full Thumb-32 space (402M valid words × ~300
// specs): the per-call `from_encoding` dominates. The prepared form
// caches the mask/pattern once so a sweep only pays the mask compare
// plus the (rare) operand-domain/guard cost per word.
//
// Unlike `ThumbLookupTable` (a dense 65536-entry array, infeasible for
// the 4 GB Thumb-32 space), this keeps the linear scan but removes the
// redundant recomputation — enough to make a one-shot Thumb-32
// decoder-vs-spec sweep practical for CI / nightly verification.

/// A `MatchEntry` paired with its precomputed [`EncodingMaskPattern`].
///
/// Build a slice of these once via [`prepare_matcher`], then call
/// [`matches_any_prepared`] per word. `Copy` so callers can cheaply
/// filter the prepared set (e.g. prune by opcode prefix) before a sweep.
#[derive(Clone, Copy)]
pub struct PreparedEntry<'s, S: 'static> {
    pub entry: &'s MatchEntry<S>,
    pub mp: EncodingMaskPattern,
}

/// Precompute the mask/pattern for each spec so repeated matching does
/// not re-derive it. Pairs with [`matches_any_prepared`].
///
/// Reads `entry.mask_pattern` directly — the const-fn `match_entry*`
/// constructors filled it at compile time, so this function just
/// builds the `(entry, mp)` pairing and copies the precomputed value
/// instead of recomputing `from_encoding` per spec (S-4 (a) follow-up).
pub fn prepare_matcher<S: 'static>(specs: &[MatchEntry<S>]) -> Vec<PreparedEntry<'_, S>> {
    specs
        .iter()
        .map(|entry| PreparedEntry {
            entry,
            mp: entry.mask_pattern,
        })
        .collect()
}

/// Return `true` iff some prepared spec accepts `word` — i.e. the width
/// gate, mask/pattern, operand-domain, and guard all pass.
///
/// Equivalent to `match_word(word, specs).is_some()` for the same spec
/// set, but without per-call `from_encoding` recomputation. It skips the
/// specificity tie-break (irrelevant to a boolean accept) and
/// short-circuits on the first fully-passing spec.
pub fn matches_any_prepared<S: 'static>(word: u32, prepared: &[PreparedEntry<'_, S>]) -> bool {
    for pe in prepared {
        let mp = &pe.mp;
        // Width gate: a 16-bit spec cannot claim a word with high bits set.
        if mp.width == 2 && (word >> 16) != 0 {
            continue;
        }
        if (word & mp.mask) != mp.pattern {
            continue;
        }
        let mut operand_values = [0u64; MAX_ENCODED_OPERANDS];
        let operand_count = extract_operands(
            word,
            pe.entry.spec.encoding.operand_fields,
            &mut operand_values,
        );
        if !operand_values_in_domain(pe.entry.spec.operands, &operand_values[..operand_count]) {
            continue;
        }
        if let Some(guard) = pe.entry.guard
            && !guard(&operand_values[..operand_count])
        {
            continue;
        }
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// Gap-word classification (coverage accounting)
// ---------------------------------------------------------------------------

/// Classification of a decoder-accepted word that the normal matcher
/// rejects — the per-word primitive behind the derived coverage
/// accounting (replaces hand-maintained per-kind snapshot numbers).
///
/// A word is *narrowed* only when some entry's mask/pattern and guard
/// accept it and the rejection is attributable purely to operand-domain
/// exclusions on that same entry — "this word fails on this spec's
/// register domain alone", not "something matched after relaxation"
/// (which could absorb structurally-unclaimed words into a sibling
/// spec; smart-friend review 2026-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GapClass {
    /// Only register-kind domains (`Register` / `RegisterExcluding`)
    /// fail on some candidate entry — accounted register narrowing
    /// ([2a]: SP/PC exclusions and friends).
    NarrowedRegister,
    /// Only immediate-kind domains fail on some candidate entry —
    /// accounted immediate narrowing (annotated exclusions such as the
    /// literal-NEG self-read window).
    NarrowedImmediate,
    /// Every candidate entry fails on both register and immediate
    /// domains simultaneously (e.g. Rt=SP *and* imm12 < 8).
    NarrowedMixed,
    /// No entry's mask/pattern + guard accept the word at all —
    /// genuinely unclaimed encoding space ([1]/[2b]/[3] territory).
    Structural,
}

/// Classify a gap word against the prepared spec set. See [`GapClass`].
///
/// Guard contract: guards are evaluated on operand values extracted
/// from the raw word, which may lie outside the normal domains — guards
/// must therefore be total over full field-capacity values (existing
/// guards are pure bit arithmetic, satisfying this).
pub fn classify_gap_word<S: 'static>(word: u32, prepared: &[PreparedEntry<'_, S>]) -> GapClass {
    let mut saw_reg_only = false;
    let mut saw_imm_only = false;
    let mut saw_mixed = false;

    for pe in prepared {
        let mp = &pe.mp;
        if mp.width == 2 && (word >> 16) != 0 {
            continue;
        }
        if (word & mp.mask) != mp.pattern {
            continue;
        }
        let mut operand_values = [0u64; MAX_ENCODED_OPERANDS];
        let operand_count = extract_operands(
            word,
            pe.entry.spec.encoding.operand_fields,
            &mut operand_values,
        );
        if let Some(guard) = pe.entry.guard
            && !guard(&operand_values[..operand_count])
        {
            continue;
        }
        let mut reg_fail = false;
        let mut imm_fail = false;
        for (i, value) in operand_values[..operand_count].iter().enumerate() {
            let Some(def) = pe.entry.spec.operands.get(i) else {
                // More encoded fields than operand defs — treat as a
                // structural mismatch for this entry.
                reg_fail = false;
                imm_fail = false;
                break;
            };
            match def.kind {
                OperandKind::Register { max } => {
                    if *value > max as u64 {
                        reg_fail = true;
                    }
                }
                OperandKind::RegisterExcluding { max, excluded_mask } => {
                    let ok = *value <= max as u64
                        && (*value >= 32 || (excluded_mask >> *value) & 1 == 0);
                    if !ok {
                        reg_fail = true;
                    }
                }
                OperandKind::Immediate { min, max } => {
                    if *value < min || *value > max {
                        imm_fail = true;
                    }
                }
                OperandKind::Flag => {
                    if *value > 1 {
                        imm_fail = true;
                    }
                }
            }
        }
        match (reg_fail, imm_fail) {
            (true, false) => saw_reg_only = true,
            (false, true) => saw_imm_only = true,
            (true, true) => saw_mixed = true,
            // (false, false) would mean the normal matcher accepts the
            // word — callers only pass words it rejected, but guard
            // against misuse by ignoring.
            (false, false) => {}
        }
    }

    if saw_reg_only {
        GapClass::NarrowedRegister
    } else if saw_imm_only {
        GapClass::NarrowedImmediate
    } else if saw_mixed {
        GapClass::NarrowedMixed
    } else {
        GapClass::Structural
    }
}

// ---------------------------------------------------------------------------
// Lookup table acceleration (Thumb-16)
// ---------------------------------------------------------------------------
//
// ## Why a 65536-entry table (technology selection rationale)
//
// `match_word` does a linear scan over the spec slice (one mask check
// + operand-domain check per spec). For RP2040's 78-spec set this
// works out to ~440 ns/word in release mode (full 65536-word sweep =
// 28.67 ms). That's fine for one-shot validation but ~100× too slow
// to consider as a runtime decoder replacement on a hot path.
//
// `ThumbLookupTable` precomputes one linear scan per 16-bit word and
// stores the resulting spec index in an array. Lookup is then a single
// array index plus operand re-extraction:
//
//     RP2040 release-mode benchmark, 78-spec set:
//       linear:  438 ns/word, 28.67 ms / 65k sweep
//       build:    30 ms one-time
//       lookup:   4.8 ns/word, 0.31 ms / 65k sweep
//       speedup:  92×
//
// 5 ns/word is comparable to the hand-written `decode()` (which is
// dominated by branch-prediction and memory-load latencies of a
// similar order). This makes the table viable as:
//
//   1. CI integrity checker (current use)        — speed irrelevant
//   2. Future runtime decoder generator          — speed sufficient
//
// Memory cost is 128 KB (u16 × 65536) per spec set. Acceptable for
// native binaries; the WASM build can either:
//   - precompute the table at build time via `build.rs`
//   - lazy-build at startup (≈30 ms one-time, behind `OnceLock`)
//
// Thumb-32 is *not* covered by this table — the encoding space is
// 4 GB, far beyond memory budgets. Thumb-32 acceleration would need a
// trie or two-stage table (top 16 bits of hw1 → secondary table). See
// the deferred work in `matcher_thumb32.rs` (not yet implemented).

/// 65536-entry lookup table mapping every 16-bit Thumb word to either
/// the index of its matching spec (in the spec slice given at build
/// time) or `NO_MATCH`.
///
/// Build cost is O(N × 65536) where N is the number of specs (one
/// linear scan per word). Lookup cost is O(1) — a single array index
/// plus the match-result reconstruction.
///
/// Memory: 128 KB (u16 × 65536). See module-level rationale above for
/// the trade-off vs `match_word` linear scan.
pub struct ThumbLookupTable<S: 'static> {
    /// Per-word spec index. `u16::MAX` means no match.
    table: Box<[u16; 65536]>,
    specs: &'static [MatchEntry<S>],
}

/// Sentinel for "no spec matches this word".
pub const NO_MATCH: u16 = u16::MAX;

impl<S: 'static> ThumbLookupTable<S> {
    /// Build the table by exhaustively running [`match_word`] over the
    /// entire 16-bit space. One-time cost; the resulting table can be
    /// reused for any number of subsequent lookups.
    ///
    /// Panics if more than 65535 specs are passed (the index is `u16`).
    pub fn build(specs: &'static [MatchEntry<S>]) -> Self {
        assert!(
            specs.len() < (u16::MAX as usize),
            "spec slice exceeds u16 index range"
        );
        let mut table: Box<[u16; 65536]> = vec![NO_MATCH; 65536]
            .into_boxed_slice()
            .try_into()
            .expect("65536-len boxed slice");

        for hw in 0u32..=0xFFFF {
            if let Some(matched) = match_word(hw, specs) {
                // Find spec position by pointer identity. Specs are
                // `&'static InstructionSpec`, so address equality is
                // sound.
                let target = matched.spec as *const InstructionSpec<S>;
                if let Some(idx) = specs
                    .iter()
                    .position(|e| std::ptr::eq(e.spec as *const _, target))
                {
                    table[hw as usize] = idx as u16;
                }
            }
        }

        Self { table, specs }
    }

    /// O(1) lookup. Returns the matching spec and re-extracted operand
    /// values, or `None` if the word does not match any spec.
    #[inline]
    pub fn lookup<'a>(&'a self, word: u16) -> Option<MatchResult<'a, S>> {
        let idx = self.table[word as usize];
        if idx == NO_MATCH {
            return None;
        }
        let entry = &self.specs[idx as usize];
        let mut operand_values = [0u64; MAX_ENCODED_OPERANDS];
        let operand_count = extract_operands(
            word as u32,
            entry.spec.encoding.operand_fields,
            &mut operand_values,
        );
        Some(MatchResult {
            spec: entry.spec,
            operand_values,
            operand_count,
            _marker: core::marker::PhantomData,
        })
    }

    /// Lower-level lookup that returns just the spec index, or
    /// `NO_MATCH`. Useful for bulk-scan tests where the operand values
    /// are derived later.
    #[inline]
    pub fn lookup_index(&self, word: u16) -> u16 {
        self.table[word as usize]
    }

    pub fn specs(&self) -> &'static [MatchEntry<S>] {
        self.specs
    }
}

// ---------------------------------------------------------------------------
// Match-set validation
// ---------------------------------------------------------------------------

/// A pair of specs whose mask/pattern + guard combination cannot be
/// disambiguated by the matcher (i.e., would both accept some word).
#[derive(Debug)]
pub struct AmbiguousPair {
    pub a_index: usize,
    pub a_name: &'static str,
    pub b_index: usize,
    pub b_name: &'static str,
    pub message: &'static str,
}

/// True if two specs are guaranteed to never accept the same word
/// because their declared operand domains carve out disjoint regions
/// of encoding space.
///
/// Used by [`validate_match_set`] to recognise that a pair like
/// `MOV.W imm12 ∈ 0..=0x3FF` vs `MOV.W imm12 ∈ 0x400..=0xFFF` is not
/// actually ambiguous — the runtime matcher rejects out-of-range
/// operands via [`operand_values_in_domain`], so the partition is
/// already enforced by the spec-side `OperandKind` range and no
/// explicit `match_guard` is needed.
///
/// Two cases:
///   1. **operand vs operand**: same bit layout, but the `OperandKind`
///      ranges are disjoint (e.g. imm12 ∈ 0..=0x3FF vs 0x400..=0xFFF).
///   2. **operand vs baked**: bits that are an operand on one spec are
///      *fixed* on the other. If the fixed value falls outside the
///      operand's declared range, no word can satisfy both. Example:
///      `ORR.W` plain-register form has `Rn` as an operand
///      (`Register { max: 12 }`), while `LSL.W` shifted form bakes
///      Rn=15 into its `base`. The fixed 15 lies outside 0..=12.
fn operands_have_disjoint_domains<S: 'static>(
    a: &InstructionSpec<S>,
    b: &InstructionSpec<S>,
) -> bool {
    // Case 1 + 2: scan a's operands, look at b's view of the same bits.
    if operand_fixed_disjoint_one_way(a, b) {
        return true;
    }
    // Symmetric case: b's operand vs a's baked.
    operand_fixed_disjoint_one_way(b, a)
}

fn operand_fixed_disjoint_one_way<S: 'static>(
    a: &InstructionSpec<S>,
    b: &InstructionSpec<S>,
) -> bool {
    for af in a.encoding.operand_fields {
        let Some(a_def) = a.operands.iter().find(|o| o.name == af.name) else {
            continue;
        };

        // Try to find the same bit layout as an operand on b.
        if let Some(bf) = b
            .encoding
            .operand_fields
            .iter()
            .find(|bf| operand_fields_share_bits(af, bf))
        {
            if let Some(b_def) = b.operands.iter().find(|o| o.name == bf.name)
                && domains_disjoint(&a_def.kind, &b_def.kind)
            {
                return true;
            }
            // Fall through: even if same bits map to operands on both
            // sides, ranges might still overlap — keep scanning.
            continue;
        }

        // Not an operand on b → those bits are fixed (part of b's mask).
        // Extract the fixed value b assigns to af's bit layout, then
        // check if it falls outside a_def's declared range.
        let baked = extract_baked_value(b.encoding.base, af.bits);
        if !operand_range_contains(&a_def.kind, baked) {
            return true;
        }
    }
    false
}

#[inline]
fn extract_baked_value(base: u32, bits: &[BitRange]) -> u64 {
    // Reuse the same MSB-first concatenation as `extract_operands`, so
    // the value matches what `match_word` would have observed had this
    // been an operand.
    let mut value: u64 = 0;
    for range in bits {
        let lsb = range.lsb as u32;
        let width = range.width as u32;
        let chunk_mask: u32 = if width >= 32 {
            u32::MAX
        } else {
            (1u32 << width) - 1
        };
        let chunk = (base >> lsb) & chunk_mask;
        value = (value << width) | (chunk as u64);
    }
    value
}

#[inline]
fn operand_range_contains(kind: &OperandKind, value: u64) -> bool {
    match kind {
        OperandKind::Register { max } => value <= *max as u64,
        OperandKind::RegisterExcluding { max, excluded_mask } => {
            // Shift-guard mirrors `operand_values_in_domain` — see there.
            value <= *max as u64 && (value >= 32 || (excluded_mask >> value) & 1 == 0)
        }
        OperandKind::Immediate { min, max } => value >= *min && value <= *max,
        OperandKind::Flag => value <= 1,
    }
}

#[inline]
fn operand_fields_share_bits(a: &OperandField, b: &OperandField) -> bool {
    if a.bits.len() != b.bits.len() {
        return false;
    }
    a.bits
        .iter()
        .zip(b.bits.iter())
        .all(|(ab, bb)| ab.lsb == bb.lsb && ab.width == bb.width)
}

#[inline]
fn domains_disjoint(a: &OperandKind, b: &OperandKind) -> bool {
    match (a, b) {
        (
            OperandKind::Immediate { min: amn, max: amx },
            OperandKind::Immediate { min: bmn, max: bmx },
        ) => amx < bmn || bmx < amn,
        // Register ranges always start at 0 — never disjoint.
        // Flag is {0,1} — never disjoint with itself.
        // Mixed kinds — can't reliably claim disjoint.
        _ => false,
    }
}

/// Validate that the spec set partitions encoding space without
/// matcher-visible ambiguity.
///
/// Returns errors for spec pairs where:
/// - both have the same mask + pattern (overlapping fixed bits)
/// - **and** neither has a guard, or one's guard always accepts the
///   inputs the other would also accept (we approximate this by:
///   "if both have guards, accept; if exactly one has a guard, error").
///
/// This is a conservative check — guard logic is opaque to us, so we
/// trust that two guarded specs with identical masks have been written
/// to be mutually exclusive. The caller's encoding-round-trip tests are
/// the authoritative check that guards are actually correct.
pub fn validate_match_set<S: 'static>(specs: &[MatchEntry<S>]) -> Vec<AmbiguousPair> {
    let mut errors = Vec::new();
    let mps: Vec<EncodingMaskPattern> = specs
        .iter()
        .map(|e| EncodingMaskPattern::from_encoding(&e.spec.encoding))
        .collect();

    for i in 0..specs.len() {
        for j in (i + 1)..specs.len() {
            let mp_i = mps[i];
            let mp_j = mps[j];
            if mp_i.width != mp_j.width {
                continue;
            }

            // Detect mask/pattern collision: words that satisfy both
            // (word & mask_i == pattern_i) and (word & mask_j == pattern_j).
            // Equivalent: (pattern_i & mask_j) == (pattern_j & mask_i)
            // when restricted to the intersection of the masks.
            let common = mp_i.mask & mp_j.mask;
            if (mp_i.pattern & common) != (mp_j.pattern & common) {
                continue; // No word can satisfy both.
            }

            let g_i = specs[i].guard.is_some();
            let g_j = specs[j].guard.is_some();

            // Subset relationship between masks. If one mask is a strict
            // superset of the other, the more-specific spec's `match_word`
            // specificity tie-break (popcount of mask) always wins for the
            // subset region, so the pair is unambiguous regardless of
            // guards.
            let mask_i_in_j = (mp_i.mask & mp_j.mask) == mp_j.mask; // j ⊆ i
            let mask_j_in_i = (mp_i.mask & mp_j.mask) == mp_i.mask; // i ⊆ j
            let strict_subset = (mask_i_in_j && !mask_j_in_i) || (!mask_i_in_j && mask_j_in_i);
            if strict_subset {
                continue;
            }

            // OperandKind range partition: at runtime `match_word` calls
            // `operand_values_in_domain`, which rejects words whose
            // operand bits sit outside the spec's `OperandKind` range.
            // If the two specs share an operand position whose declared
            // ranges are disjoint, no word can satisfy both at runtime
            // — the pair is unambiguous, no `match_guard` needed.
            if operands_have_disjoint_domains(specs[i].spec, specs[j].spec) {
                continue;
            }

            // If both guarded, trust the author. If neither, ambiguous.
            // If exactly one guarded and masks are equal, the guard-less
            // spec shadows the guarded one across the whole space.
            let message: Option<&'static str> = match (g_i, g_j) {
                (false, false) => Some("both specs have no guard; mask/pattern overlap"),
                (true, false) | (false, true) => Some(
                    "one spec has a guard while the other does not; the guard-less spec shadows the guarded one",
                ),
                (true, true) => None,
            };

            if let Some(message) = message {
                errors.push(AmbiguousPair {
                    a_index: i,
                    a_name: specs[i].spec.name,
                    b_index: j,
                    b_name: specs[j].spec.name,
                    message,
                });
            }
        }
    }

    errors
}

// ---------------------------------------------------------------------------
// Combined spec set validation
// ---------------------------------------------------------------------------

/// Either kind of error [`validate_specs`] can return: a single
/// malformed [`InstructionSpec`] (caught by
/// [`spec_validator::validate`]) or a matcher-visible ambiguous pair
/// (caught by [`validate_match_set`]).
#[derive(Debug)]
pub enum SpecSetError {
    Malformed(ValidationError),
    Ambiguous(AmbiguousPair),
}

/// Run both [`spec_validator::validate`] (intra-spec well-formedness)
/// and [`validate_match_set`] (inter-spec partition) over a spec set,
/// returning every error from either layer as a unified
/// `Vec<SpecSetError>`.
///
/// Intra-spec errors are reported first; ambiguity checking still
/// runs even when malformed specs exist, since callers typically
/// want to see all problems at once rather than fix one and re-run.
/// Pure ambiguity callers can keep using [`validate_match_set`]
/// directly — this helper is for the common case where a SoC test
/// wants a single all-clear assertion across both layers.
pub fn validate_specs<S: 'static>(specs: &[MatchEntry<S>]) -> Vec<SpecSetError> {
    let mut errors = Vec::new();
    for entry in specs {
        for e in spec_validator::validate(entry.spec) {
            errors.push(SpecSetError::Malformed(e));
        }
    }
    for e in validate_match_set(specs) {
        errors.push(SpecSetError::Ambiguous(e));
    }
    errors
}

// ---------------------------------------------------------------------------
// Annotation consistency verification
// ---------------------------------------------------------------------------

/// A single annotation-consistency failure raised by
/// [`verify_match_entry_annotations`].
#[derive(Debug)]
pub struct AnnotationError {
    pub spec_name: &'static str,
    pub message: String,
}

/// Verify that every `CoverageGapReason` annotation on a match entry
/// is backed by a real narrowing in the spec it decorates.
///
/// Without this load-bearing check, an annotation can drift silently
/// — e.g. someone widens an operand's `Register { max }` back to the
/// full encoding range while leaving the
/// [`CoverageGapReason::RegisterDomainNarrowing`] annotation in
/// place. The annotation becomes a lie and the CI snapshot loses its
/// "intentional gap" justification.
///
/// Variant rules:
///   - `RegisterDomainNarrowing { operand }` — the named operand must
///     exist on the spec, be `OperandKind::Register`, and have its
///     `max` strictly less than what the encoding field's bit width
///     could hold.
///   - `ImmediateRangeNarrowing { operand }` — the named operand must
///     exist and be `OperandKind::Immediate`, with either `min > 0`
///     or `max < (1 << field_bits) - 1`.
///   - `SeededThumbTarget { operand }` — the named operand must
///     exist on the spec. The actual seed lives in the `setup`
///     function (opaque), so we only check the structural
///     prerequisite.
///   - `DecoderPermissive { reserved_bit }` — `reserved_bit` must
///     fit within the spec's encoding width.
///   - `ExecuteUnimplemented` / `EmptyRegisterListExcluded` /
///     `SpecPortingPending` — free-form on `MatchEntry`; no spec-
///     side check required.
pub fn verify_match_entry_annotations<S: 'static>(
    entry: &MatchEntry<S>,
) -> Result<(), AnnotationError> {
    for ann in entry.annotations {
        verify_one_annotation(entry.spec, ann)?;
    }
    Ok(())
}

fn verify_one_annotation<S: 'static>(
    spec: &InstructionSpec<S>,
    ann: &CoverageGapReason,
) -> Result<(), AnnotationError> {
    match ann {
        CoverageGapReason::RegisterDomainNarrowing { operand } => {
            verify_register_narrowing(spec, operand)
        }
        CoverageGapReason::ImmediateRangeNarrowing { operand } => {
            verify_immediate_narrowing(spec, operand)
        }
        CoverageGapReason::SeededThumbTarget { operand } => {
            if spec.operands.iter().any(|o| o.name == *operand) {
                Ok(())
            } else {
                Err(AnnotationError {
                    spec_name: spec.name,
                    message: format!("SeededThumbTarget references unknown operand {operand:?}"),
                })
            }
        }
        CoverageGapReason::DecoderPermissive { reserved_bit } => {
            let total_bits = (spec.encoding.width as u32) * 8;
            if (*reserved_bit as u32) < total_bits {
                Ok(())
            } else {
                Err(AnnotationError {
                    spec_name: spec.name,
                    message: format!(
                        "DecoderPermissive::reserved_bit = {reserved_bit} is out of \
                         encoding width ({total_bits} bits)"
                    ),
                })
            }
        }
        CoverageGapReason::ExecuteUnimplemented
        | CoverageGapReason::EmptyRegisterListExcluded
        | CoverageGapReason::SpecPortingPending => Ok(()),
    }
}

fn field_bit_width<S: 'static>(spec: &InstructionSpec<S>, name: &str) -> Option<u32> {
    let field = spec
        .encoding
        .operand_fields
        .iter()
        .find(|f| f.name == name)?;
    Some(field.bits.iter().map(|r| r.width as u32).sum())
}

fn field_max_value<S: 'static>(spec: &InstructionSpec<S>, name: &str) -> Option<u64> {
    let bits = field_bit_width(spec, name)?;
    if bits >= 64 {
        Some(u64::MAX)
    } else {
        Some((1u64 << bits) - 1)
    }
}

fn verify_register_narrowing<S: 'static>(
    spec: &InstructionSpec<S>,
    operand: &str,
) -> Result<(), AnnotationError> {
    let def = spec
        .operands
        .iter()
        .find(|o| o.name == operand)
        .ok_or_else(|| AnnotationError {
            spec_name: spec.name,
            message: format!("RegisterDomainNarrowing references unknown operand {operand:?}"),
        })?;
    // `excluded` participates in the narrowing test: a RegisterExcluding
    // domain with max == field capacity but a non-empty exclusion mask is
    // still a genuine narrowing.
    let (max, excluded) = match def.kind {
        OperandKind::Register { max } => (max as u64, 0u32),
        OperandKind::RegisterExcluding { max, excluded_mask } => (max as u64, excluded_mask),
        ref other => {
            return Err(AnnotationError {
                spec_name: spec.name,
                message: format!(
                    "RegisterDomainNarrowing on {operand:?} but operand kind is {other:?}"
                ),
            });
        }
    };
    let field_max = field_max_value(spec, operand).ok_or_else(|| AnnotationError {
        spec_name: spec.name,
        message: format!(
            "RegisterDomainNarrowing on {operand:?} but operand has no encoding field"
        ),
    })?;
    if max >= field_max && excluded == 0 {
        return Err(AnnotationError {
            spec_name: spec.name,
            message: format!(
                "RegisterDomainNarrowing {{ operand: {operand:?} }} is a lie — \
                 max={max} but field allows up to {field_max} (no narrowing)"
            ),
        });
    }
    Ok(())
}

fn verify_immediate_narrowing<S: 'static>(
    spec: &InstructionSpec<S>,
    operand: &str,
) -> Result<(), AnnotationError> {
    let def = spec
        .operands
        .iter()
        .find(|o| o.name == operand)
        .ok_or_else(|| AnnotationError {
            spec_name: spec.name,
            message: format!("ImmediateRangeNarrowing references unknown operand {operand:?}"),
        })?;
    let (min, max) = match def.kind {
        OperandKind::Immediate { min, max } => (min, max),
        ref other => {
            return Err(AnnotationError {
                spec_name: spec.name,
                message: format!(
                    "ImmediateRangeNarrowing on {operand:?} but operand kind is {other:?}"
                ),
            });
        }
    };
    let field_max = field_max_value(spec, operand).ok_or_else(|| AnnotationError {
        spec_name: spec.name,
        message: format!(
            "ImmediateRangeNarrowing on {operand:?} but operand has no encoding field"
        ),
    })?;
    if min == 0 && max >= field_max {
        return Err(AnnotationError {
            spec_name: spec.name,
            message: format!(
                "ImmediateRangeNarrowing {{ operand: {operand:?} }} is a lie — \
                 range [{min}, {max}] equals or exceeds field range [0, {field_max}]"
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit_range_mask_basic() {
        assert_eq!(bit_range_mask(&BitRange { lsb: 0, width: 4 }), 0x0000_000F);
        assert_eq!(bit_range_mask(&BitRange { lsb: 16, width: 4 }), 0x000F_0000);
        assert_eq!(bit_range_mask(&BitRange { lsb: 28, width: 4 }), 0xF000_0000);
    }

    #[test]
    fn domains_disjoint_immediate_pairs() {
        // Disjoint: [0..=0x3FF] vs [0x400..=0xFFF]
        assert!(domains_disjoint(
            &OperandKind::Immediate { min: 0, max: 0x3FF },
            &OperandKind::Immediate {
                min: 0x400,
                max: 0xFFF,
            },
        ));
        // Order-independent.
        assert!(domains_disjoint(
            &OperandKind::Immediate {
                min: 0x400,
                max: 0xFFF,
            },
            &OperandKind::Immediate { min: 0, max: 0x3FF },
        ));
        // Overlapping at the boundary: 0..=0x400 vs 0x400..=0xFFF share 0x400.
        assert!(!domains_disjoint(
            &OperandKind::Immediate { min: 0, max: 0x400 },
            &OperandKind::Immediate {
                min: 0x400,
                max: 0xFFF,
            },
        ));
    }

    #[test]
    fn domains_disjoint_register_always_overlaps() {
        // Register ranges always start at 0; never disjoint with each other.
        assert!(!domains_disjoint(
            &OperandKind::Register { max: 7 },
            &OperandKind::Register { max: 12 },
        ));
        assert!(!domains_disjoint(
            &OperandKind::Register { max: 0 },
            &OperandKind::Register { max: 15 },
        ));
    }

    #[test]
    fn domains_disjoint_mixed_kinds_conservative() {
        // Mixed kinds: validator stays conservative (never claims disjoint).
        assert!(!domains_disjoint(
            &OperandKind::Register { max: 12 },
            &OperandKind::Immediate { min: 13, max: 0xFF },
        ));
    }

    #[test]
    fn extract_baked_value_simple() {
        // Single 4-bit field at lsb=0.
        let bits = &[BitRange { lsb: 0, width: 4 }];
        assert_eq!(extract_baked_value(0x0000_EA4F, bits), 0xF);
        assert_eq!(extract_baked_value(0x0000_EA40, bits), 0x0);
    }

    #[test]
    fn extract_baked_value_split_msb_first() {
        // Split 5-bit field: top 3 bits at lsb=28, bottom 2 at lsb=22.
        // MSB-first concat: hi3 << 2 | lo2.
        let bits = &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ];
        // hi3 = 0b101 (5), lo2 = 0b11 (3), combined = 0b10111 = 0x17 (23).
        let word = (0b101u32 << 28) | (0b11u32 << 22);
        assert_eq!(extract_baked_value(word, bits), 0x17);
    }

    #[test]
    fn operand_range_contains_basic() {
        let reg = OperandKind::Register { max: 12 };
        assert!(operand_range_contains(&reg, 0));
        assert!(operand_range_contains(&reg, 12));
        assert!(!operand_range_contains(&reg, 13));
        assert!(!operand_range_contains(&reg, 15));

        let imm = OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        };
        assert!(!operand_range_contains(&imm, 0x3FF));
        assert!(operand_range_contains(&imm, 0x400));
        assert!(operand_range_contains(&imm, 0xFFF));
        assert!(!operand_range_contains(&imm, 0x1000));

        let flag = OperandKind::Flag;
        assert!(operand_range_contains(&flag, 0));
        assert!(operand_range_contains(&flag, 1));
        assert!(!operand_range_contains(&flag, 2));
    }

    #[test]
    fn operand_fields_share_bits_basic() {
        let a = OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 24, width: 4 }],
        };
        let b = OperandField {
            name: "Rd_alias",
            bits: &[BitRange { lsb: 24, width: 4 }],
        };
        let c = OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 16, width: 4 }],
        };
        assert!(operand_fields_share_bits(&a, &b)); // names differ but bits match
        assert!(!operand_fields_share_bits(&a, &c)); // names match but bits differ
    }

    // ---- verify_match_entry_annotations tests ----

    type DummyState = u8;
    fn dummy_setup(_: &mut DummyState, _: &mut crate::bus::MockBus, _: &[u64]) {}
    fn dummy_execute(_: &mut DummyState, _: &mut crate::bus::MockBus) {}

    fn make_spec(
        name: &'static str,
        encoding_base: u32,
        operand_fields: &'static [OperandField],
        operands: &'static [OperandDef],
    ) -> InstructionSpec<DummyState> {
        InstructionSpec {
            name,
            encoding: crate::isa_spec::Encoding {
                base: encoding_base,
                width: 2,
                operand_fields,
            },
            operands,
            setup: dummy_setup,
            execute: dummy_execute,
            properties: &[],
        }
    }

    /// `RegisterExcluding` domain semantics: in-range and not excluded.
    /// {0..12, 14} (SP=13 excluded) is the canonical ARM T32 use.
    #[test]
    fn register_excluding_domain() {
        let kind = OperandKind::RegisterExcluding {
            max: 14,
            excluded_mask: 1 << 13,
        };
        assert!(operand_range_contains(&kind, 0));
        assert!(operand_range_contains(&kind, 12));
        assert!(!operand_range_contains(&kind, 13)); // SP excluded
        assert!(operand_range_contains(&kind, 14)); // LR allowed
        assert!(!operand_range_contains(&kind, 15)); // above max
    }

    /// Values >= 32 must not panic the u32-mask shift even on an
    /// (invalid, unvalidated) domain with max > 31 — they are simply
    /// never excludable. (code-review-gpt P2 finding.)
    #[test]
    fn register_excluding_value_above_mask_range_no_panic() {
        let kind = OperandKind::RegisterExcluding {
            max: 63,
            excluded_mask: 1 << 13,
        };
        assert!(operand_range_contains(&kind, 32));
        assert!(operand_range_contains(&kind, 63));
        assert!(!operand_range_contains(&kind, 64));
    }

    /// The matcher must reject a word whose operand value falls in the
    /// excluded set, exactly like an out-of-range value.
    #[test]
    fn match_word_rejects_excluded_register() {
        static FIELDS: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 4 }],
        }];
        static OPERANDS: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::RegisterExcluding {
                max: 14,
                excluded_mask: 1 << 13,
            },
        }];
        let spec = Box::leak(Box::new(make_spec("rex", 0xB000, FIELDS, OPERANDS)));
        let specs = vec![match_entry(spec)];
        assert!(match_word(0xB00C, &specs).is_some()); // Rd=12
        assert!(match_word(0xB00D, &specs).is_none()); // Rd=13 excluded
        assert!(match_word(0xB00E, &specs).is_some()); // Rd=14 (LR)
        assert!(match_word(0xB00F, &specs).is_none()); // Rd=15 above max
    }

    /// `RegisterDomainNarrowing` annotation is truthful for a
    /// `RegisterExcluding` domain whose max equals the field capacity
    /// but which excludes at least one register.
    #[test]
    fn verify_register_narrowing_accepts_excluding_full_max() {
        static FIELDS: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 4 }],
        }];
        static OPERANDS: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::RegisterExcluding {
                max: 15,
                excluded_mask: 1 << 13,
            },
        }];
        let spec = make_spec("rex", 0, FIELDS, OPERANDS);
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" }],
        );
        assert!(verify_match_entry_annotations(&entry).is_ok());
    }

    /// `matches_any_prepared` must agree with `match_word(..).is_some()`
    /// on every word — it is the load-bearing equivalence the Thumb-32
    /// sweep gate relies on. Exercises the mask compare, operand-domain
    /// narrowing (Rd max 12 vs 15), an encoding guard, and the width gate
    /// (words with high bits set vs width-2 specs).
    #[test]
    fn matches_any_prepared_agrees_with_match_word() {
        static FIELDS: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 4 }],
        }];
        static OPS_NARROW: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 12 },
        }];
        static OPS_FULL: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 15 },
        }];
        let spec_a = Box::leak(Box::new(make_spec("a", 0xB000, FIELDS, OPS_NARROW)));
        let spec_b = Box::leak(Box::new(make_spec("b", 0xC000, FIELDS, OPS_FULL)));
        let specs = vec![
            match_entry(spec_a),
            match_entry_with_guard(spec_b, |ops: &[u64]| ops[0] >= 4),
        ];
        let prepared = prepare_matcher(&specs);
        // Sweep past 0xFFFF so the width gate (width-2 spec vs high-bit
        // word) is exercised on both sides.
        for w in 0u32..=0x1_FFFF {
            assert_eq!(
                matches_any_prepared(w, &prepared),
                match_word(w, &specs).is_some(),
                "disagreement at word {w:#06X}"
            );
        }
    }

    #[test]
    fn verify_register_domain_narrowing_accepts_narrowed() {
        // Register field is 4 bits (max possible = 15); spec narrows to max = 12.
        static FIELDS: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 4 }],
        }];
        static OPERANDS: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 12 },
        }];
        let spec = make_spec("test", 0, FIELDS, OPERANDS);
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" }],
        );
        assert!(verify_match_entry_annotations(&entry).is_ok());
    }

    #[test]
    fn verify_register_domain_narrowing_rejects_full_range() {
        // Register field is 4 bits, spec has max = 15 (no narrowing) → lie.
        static FIELDS: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 4 }],
        }];
        static OPERANDS: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 15 },
        }];
        let spec = make_spec("test", 0, FIELDS, OPERANDS);
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" }],
        );
        let err = verify_match_entry_annotations(&entry).unwrap_err();
        assert!(err.message.contains("is a lie"));
    }

    #[test]
    fn verify_immediate_range_narrowing_accepts_min_above_zero() {
        // Field 5 bits (max 31); spec has min=2 (narrowed by min, not max).
        static FIELDS: &[OperandField] = &[OperandField {
            name: "imm",
            bits: &[BitRange { lsb: 0, width: 5 }],
        }];
        static OPERANDS: &[OperandDef] = &[OperandDef {
            name: "imm",
            kind: OperandKind::Immediate { min: 2, max: 31 },
        }];
        let spec = make_spec("test", 0, FIELDS, OPERANDS);
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[CoverageGapReason::ImmediateRangeNarrowing { operand: "imm" }],
        );
        assert!(verify_match_entry_annotations(&entry).is_ok());
    }

    #[test]
    fn verify_immediate_range_narrowing_rejects_full_range() {
        // Field 5 bits, spec covers full [0, 31] — no narrowing.
        static FIELDS: &[OperandField] = &[OperandField {
            name: "imm",
            bits: &[BitRange { lsb: 0, width: 5 }],
        }];
        static OPERANDS: &[OperandDef] = &[OperandDef {
            name: "imm",
            kind: OperandKind::Immediate { min: 0, max: 31 },
        }];
        let spec = make_spec("test", 0, FIELDS, OPERANDS);
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[CoverageGapReason::ImmediateRangeNarrowing { operand: "imm" }],
        );
        let err = verify_match_entry_annotations(&entry).unwrap_err();
        assert!(err.message.contains("is a lie"));
    }

    #[test]
    fn verify_unknown_operand_name_rejected() {
        static FIELDS: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 4 }],
        }];
        static OPERANDS: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 12 },
        }];
        let spec = make_spec("test", 0, FIELDS, OPERANDS);
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[CoverageGapReason::RegisterDomainNarrowing { operand: "Rx" }],
        );
        let err = verify_match_entry_annotations(&entry).unwrap_err();
        assert!(err.message.contains("unknown operand"));
    }

    #[test]
    fn verify_decoder_permissive_bit_in_range() {
        let spec = make_spec("test", 0, &[], &[]);
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[CoverageGapReason::DecoderPermissive { reserved_bit: 3 }],
        );
        assert!(verify_match_entry_annotations(&entry).is_ok());
    }

    #[test]
    fn verify_decoder_permissive_bit_out_of_range() {
        let spec = make_spec("test", 0, &[], &[]);
        // encoding.width = 2 bytes = 16 bits; bit 16 is out of range.
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[CoverageGapReason::DecoderPermissive { reserved_bit: 16 }],
        );
        let err = verify_match_entry_annotations(&entry).unwrap_err();
        assert!(err.message.contains("out of"));
    }

    // ---- validate_specs combined check tests ----

    #[test]
    fn validate_specs_clean_set_returns_empty() {
        // Two distinct, well-formed specs at different base values.
        static FIELDS_A: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        }];
        static OPS_A: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 7 },
        }];
        static FIELDS_B: &[OperandField] = &[OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        }];
        static OPS_B: &[OperandDef] = &[OperandDef {
            name: "Rn",
            kind: OperandKind::Register { max: 7 },
        }];
        let spec_a: &'static _ = Box::leak(Box::new(make_spec("a", 0x1000, FIELDS_A, OPS_A)));
        let spec_b: &'static _ = Box::leak(Box::new(make_spec("b", 0x2000, FIELDS_B, OPS_B)));
        let entries = vec![match_entry(spec_a), match_entry(spec_b)];
        let errs = validate_specs(&entries);
        assert!(errs.is_empty(), "expected no errors, got {errs:?}");
    }

    #[test]
    fn validate_specs_surfaces_malformed_then_ambiguous() {
        // Spec A is malformed: operand name mismatch between
        // encoding.operand_fields and operands.
        static FIELDS_A: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        }];
        static OPS_A_BAD: &[OperandDef] = &[OperandDef {
            name: "WRONG_NAME",
            kind: OperandKind::Register { max: 7 },
        }];
        // Spec B + C share the same encoding base/mask with no guard —
        // ambiguous pair.
        static FIELDS_BC: &[OperandField] = &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        }];
        static OPS_BC: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 7 },
        }];
        let spec_a: &'static _ = Box::leak(Box::new(make_spec("a", 0x1000, FIELDS_A, OPS_A_BAD)));
        let spec_b: &'static _ = Box::leak(Box::new(make_spec("b", 0x2000, FIELDS_BC, OPS_BC)));
        let spec_c: &'static _ = Box::leak(Box::new(make_spec("c", 0x2000, FIELDS_BC, OPS_BC)));
        let entries = vec![
            match_entry(spec_a),
            match_entry(spec_b),
            match_entry(spec_c),
        ];
        let errs = validate_specs(&entries);
        let malformed = errs
            .iter()
            .filter(|e| matches!(e, SpecSetError::Malformed(_)))
            .count();
        let ambiguous = errs
            .iter()
            .filter(|e| matches!(e, SpecSetError::Ambiguous(_)))
            .count();
        assert!(malformed >= 1, "expected at least one Malformed: {errs:?}");
        assert!(ambiguous >= 1, "expected at least one Ambiguous: {errs:?}");
    }

    #[test]
    fn verify_freeform_variants_always_ok() {
        let spec = make_spec("test", 0, &[], &[]);
        let entry = match_entry_annotated(
            Box::leak(Box::new(spec)),
            &[
                CoverageGapReason::ExecuteUnimplemented,
                CoverageGapReason::EmptyRegisterListExcluded,
                CoverageGapReason::SpecPortingPending,
            ],
        );
        assert!(verify_match_entry_annotations(&entry).is_ok());
    }

    // -- Phase S-4 (a): const-eval path for EncodingMaskPattern -------------

    /// ADDS Rd, Rn, Rm (Thumb-16 reg3) encoding sample for the const-eval
    /// regression tests below.
    const CONST_EVAL_SAMPLE_ENC: crate::isa_spec::Encoding = crate::isa_spec::Encoding {
        base: 0x1800,
        width: 2,
        operand_fields: &[
            crate::isa_spec::OperandField {
                name: "Rd",
                bits: &[crate::isa_spec::BitRange { lsb: 0, width: 3 }],
            },
            crate::isa_spec::OperandField {
                name: "Rn",
                bits: &[crate::isa_spec::BitRange { lsb: 3, width: 3 }],
            },
            crate::isa_spec::OperandField {
                name: "Rm",
                bits: &[crate::isa_spec::BitRange { lsb: 6, width: 3 }],
            },
        ],
    };

    /// **Const-evaluable** — if `from_encoding`'s signature ever regresses
    /// away from `const fn`, this line fails to compile. That is the load-
    /// bearing assertion of Phase S-4 (a); the per-bit checks below are
    /// just confirmation that the const path produces the same numbers as
    /// the runtime call.
    const CONST_EVAL_SAMPLE_MP: EncodingMaskPattern =
        EncodingMaskPattern::from_encoding(&CONST_EVAL_SAMPLE_ENC);

    #[test]
    fn const_eval_produces_expected_mask_and_pattern() {
        // operand bits = [0..9), width_mask = 0xFFFF → mask = 0xFE00.
        assert_eq!(CONST_EVAL_SAMPLE_MP.mask, 0xFE00);
        // pattern = base & mask = 0x1800 & 0xFE00 = 0x1800.
        assert_eq!(CONST_EVAL_SAMPLE_MP.pattern, 0x1800);
        assert_eq!(CONST_EVAL_SAMPLE_MP.width, 2);
    }

    #[test]
    fn const_eval_matches_runtime_call() {
        let runtime = EncodingMaskPattern::from_encoding(&CONST_EVAL_SAMPLE_ENC);
        assert_eq!(CONST_EVAL_SAMPLE_MP.mask, runtime.mask);
        assert_eq!(CONST_EVAL_SAMPLE_MP.pattern, runtime.pattern);
        assert_eq!(CONST_EVAL_SAMPLE_MP.width, runtime.width);
    }

    /// Width=4 (Thumb-32) sample: the const path must take the
    /// `total_bits >= 32` branch and return `u32::MAX` for `width_mask`.
    #[test]
    fn const_eval_handles_thumb32_width_4() {
        const T32_ENC: crate::isa_spec::Encoding = crate::isa_spec::Encoding {
            // Arbitrary T3 B<cond>.W-shape base; details don't matter, the
            // point is to exercise width=4.
            base: 0x8000_F000,
            width: 4,
            operand_fields: &[crate::isa_spec::OperandField {
                name: "Rd",
                bits: &[crate::isa_spec::BitRange { lsb: 0, width: 4 }],
            }],
        };
        const T32_MP: EncodingMaskPattern = EncodingMaskPattern::from_encoding(&T32_ENC);
        // operand bits = 0x0000_000F, width_mask = u32::MAX → mask = 0xFFFF_FFF0.
        assert_eq!(T32_MP.mask, 0xFFFF_FFF0);
        assert_eq!(T32_MP.pattern, 0x8000_F000);
        assert_eq!(T32_MP.width, 4);
    }
}
