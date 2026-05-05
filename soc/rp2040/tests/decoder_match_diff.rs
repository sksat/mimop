//! Full Thumb-16 sweep: compare `match_word` against `decode_16bit`.
//!
//! Goal: prove that the spec-derived encoding matcher
//! ([`essiun_core::isa_spec::matcher`]) agrees with the hand-written
//! decoder over the entire 16-bit instruction space (65,536 words).
//!
//! If this test passes, the matcher can be used as:
//! - An integrity checker (CI catches "spec/decoder drift")
//! - A foundation for spec-driven decoder generation (level 1+)
//!
//! If it doesn't, the failures tell us exactly where the spec model
//! and the decoder diverge — useful diagnostic data.

use essiun_core::isa_spec::OperandKind;
#[allow(unused_imports)]
use essiun_core::isa_spec::matcher::match_entry_with_guard;
use essiun_core::isa_spec::matcher::{
    CoverageGapReason, MatchEntry, ThumbLookupTable, match_entry, match_entry_annotated,
    match_word, validate_match_set,
};
use essiun_rp2040::cpu::decode::{DecodedInsn, InsnKind, decode};
use essiun_rp2040::cpu::state::CpuState;
use essiun_rp2040::isa_spec::*;
use std::time::Instant;

/// Full RP2040 Thumb-16 spec set with guards added as needed for
/// matcher disambiguation.
const ALL_RP2040_SPECS: &[MatchEntry<CpuState>] = &[
    // Arithmetic (register form)
    match_entry(&ADDS_REG3),
    match_entry(&SUBS_REG3),
    match_entry(&ADCS),
    match_entry(&SBCS),
    match_entry(&RSBS),
    match_entry(&MULS),
    // Logic (register form)
    match_entry(&ANDS),
    match_entry(&EORS),
    match_entry(&ORRS),
    match_entry(&MVNS),
    match_entry(&BICS),
    // Compare / test
    match_entry(&CMP),
    match_entry(&CMN),
    match_entry(&TST),
    // Shift (register form)
    match_entry(&LSLS),
    match_entry(&LSRS),
    match_entry(&ASRS),
    match_entry(&RORS),
    // Shift by immediate
    match_entry(&LSLS_IMM5),
    match_entry(&LSRS_IMM5),
    match_entry(&ASRS_IMM5),
    // 3-bit immediate add/sub
    match_entry(&ADDS_IMM3),
    match_entry(&SUBS_IMM3),
    // 8-bit immediate
    match_entry(&MOVS_IMM8),
    match_entry(&CMP_IMM8),
    match_entry(&ADDS_IMM8),
    match_entry(&SUBS_IMM8),
    // High-register variants — Rd/Rm are intentionally restricted to
    // low registers (max=12) at the spec level. The decoder accepts
    // SP/LR/PC; the matcher does not. Annotation makes the narrowing
    // discoverable to CI/exporter consumers.
    match_entry_annotated(
        &ADD_REG_HIGH,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" },
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
        ],
    ),
    match_entry_annotated(
        &CMP_REG_HIGH,
        &[
            // High-register CMP shares HIGH_REG_OPERANDS with ADD/MOV;
            // the first operand is named "Rd" (acts as Rn here).
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" },
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
        ],
    ),
    match_entry_annotated(
        &MOV_REG_HIGH,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" },
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
        ],
    ),
    // Sign/zero extend + byte reverse
    match_entry(&SXTH),
    match_entry(&SXTB),
    match_entry(&UXTH),
    match_entry(&UXTB),
    match_entry(&REV),
    match_entry(&REV16),
    match_entry(&REVSH),
    // Load/store register form
    match_entry(&LDR_REG),
    match_entry(&STR_REG),
    match_entry(&LDRH_REG),
    match_entry(&STRH_REG),
    match_entry(&LDRB_REG),
    match_entry(&STRB_REG),
    match_entry(&LDRSB_REG),
    match_entry(&LDRSH_REG),
    // Load/store immediate form
    match_entry(&LDR_IMM5),
    match_entry(&STR_IMM5),
    match_entry(&LDRB_IMM5),
    match_entry(&STRB_IMM5),
    match_entry(&LDRH_IMM5),
    match_entry(&STRH_IMM5),
    match_entry(&LDR_LITERAL),
    // SP-relative
    match_entry(&LDR_SP_IMM8),
    match_entry(&STR_SP_IMM8),
    match_entry(&ADD_SP_IMM8),
    match_entry(&ADR),
    match_entry(&ADJUST_SP_ADD),
    match_entry(&ADJUST_SP_SUB),
    // Multi register
    match_entry(&LDM),
    match_entry(&STM),
    match_entry(&PUSH),
    match_entry(&PUSH_LR),
    match_entry(&POP),
    match_entry(&POP_PC),
    // Branches — BX/BLX restrict Rm to low registers and seed the Rm
    // pre-state to a Thumb-aligned target inside SRAM (so the runtime
    // doesn't fault). Annotation records both narrowings.
    match_entry(&B_UNCOND),
    match_entry(&B_COND),
    match_entry_annotated(
        &BX,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
            CoverageGapReason::SeededThumbTarget {
                operand: "init_Rm_seed",
            },
        ],
    ),
    match_entry_annotated(
        &BLX,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
            CoverageGapReason::SeededThumbTarget {
                operand: "init_Rm_seed",
            },
        ],
    ),
    match_entry(&BL),
    // System / hint
    match_entry(&NOP),
    match_entry(&YIELD),
    match_entry(&WFE),
    match_entry(&SEV),
    // NOP_RESERVED claims 0xBF00..0xBFFF (251 reserved hint encodings
    // that decode as NOP). Guard excludes the 5 named hints so each
    // keeps its own spec. Operand index uses the spec-side constant
    // so reordering the operand list doesn't desync the guard.
    match_entry_with_guard(&NOP_RESERVED, |ops: &[u64]| {
        let hint = ops[essiun_rp2040::isa_spec::NOP_RESERVED_OP_HINT];
        hint != 0x00 && hint != 0x10 && hint != 0x20 && hint != 0x30 && hint != 0x40
    }),
    match_entry(&CPSID),
    match_entry(&CPSIE),
    match_entry(&DSB),
    match_entry(&DMB),
    match_entry(&ISB),
];

fn all_rp2040_specs() -> &'static [MatchEntry<CpuState>] {
    ALL_RP2040_SPECS
}

#[test]
fn match_set_size_visible() {
    let specs = all_rp2040_specs();
    println!("RP2040 spec count: {}", specs.len());
    assert!(specs.len() >= 60, "expected ~70 specs");
}

/// CI gate: the full RP2040 spec set must partition encoding space
/// without matcher-visible ambiguity.
///
/// Mirrors the rp2350 / atmega328p tests of the same name. This is a
/// faster, more focused check than `match_word_agrees_with_decoder_on_thumb16`
/// (which is the stronger decoder-equivalence gate); they are
/// complementary, not redundant.
#[test]
fn full_match_set_is_unambiguous() {
    let specs = all_rp2040_specs();
    let errors = validate_match_set(specs);
    if errors.is_empty() {
        return;
    }
    eprintln!("Found {} ambiguous spec pairs:", errors.len());
    for (i, e) in errors.iter().enumerate() {
        eprintln!(
            "  {}. [{}] {} <-> [{}] {} : {}",
            i + 1,
            e.a_index,
            e.a_name,
            e.b_index,
            e.b_name,
            e.message
        );
    }
    panic!(
        "RP2040 spec set has {} ambiguous pairs (matcher-visible).",
        errors.len()
    );
}

/// CI-enforced snapshot: the spec-matcher and the hand-written decoder
/// must agree on the entire Thumb-16 encoding space (modulo a fixed,
/// documented set of decoder-only encodings).
///
/// Two invariants:
/// 1. **Spec ⊆ Decoder** — *zero* words may be matched by the spec set
///    but rejected by the decoder. If this ever > 0, either the spec
///    accidentally claims an UDF/SVC encoding or the matcher logic has
///    a bug.
/// 2. **Decoder − Spec snapshot** — the *current* set of decoder-only
///    encodings is known and broken down per variant. A regression here
///    means either: (a) someone added a spec that's incomplete, (b)
///    decoder behavior changed, or (c) a spec coverage gap closed
///    intentionally — in that case update the snapshot below.
#[test]
fn match_word_agrees_with_decoder_on_thumb16() {
    let specs = all_rp2040_specs();

    let mut spec_only = Vec::new(); // matcher matched but decoder said Undefined
    let mut decoder_only = Vec::new(); // decoder decoded but matcher returned None

    for hw in 0u16..=0xFFFF {
        // Skip 32-bit prefixes — those need a hw2 we don't have here.
        if essiun_rp2040::cpu::decode::is_32bit_prefix(hw) {
            continue;
        }

        let decoded = decode(hw, None).ok();
        let is_undefined = matches!(decoded, Some(DecodedInsn::Undefined { .. }) | None);

        let matched = match_word(hw as u32, specs).map(|m| m.spec.name);

        match (matched, is_undefined) {
            (Some(_name), true) => spec_only.push(hw),
            (None, false) => decoder_only.push(hw),
            _ => {}
        }
    }

    // Invariant 1: spec must never claim a word the decoder rejects.
    if !spec_only.is_empty() {
        let preview: Vec<String> = spec_only
            .iter()
            .take(8)
            .map(|w| format!("{w:04X}"))
            .collect();
        panic!(
            "spec matched but decoder Undefined ({} words; first 8: {:?}). \
             Either a spec is over-claiming encoding space or the matcher \
             has a bug.",
            spec_only.len(),
            preview
        );
    }

    // Invariant 2: snapshot the (decoder-only) coverage gap.
    //
    // Histogram keyed on `InsnKind` (typed) — adding a new variant to
    // `DecodedInsn` forces this match to update at compile time, and
    // renaming a variant updates both the enum and the snapshot
    // automatically. Previous string-keyed snapshot was vulnerable to
    // silent breakage when `Debug` output changed.
    let mut by_kind: std::collections::BTreeMap<InsnKind, usize> =
        std::collections::BTreeMap::new();
    for &hw in &decoder_only {
        if let Ok(insn) = decode(hw, None) {
            *by_kind.entry(insn.kind()).or_default() += 1;
        }
    }

    // Expected snapshot. Each entry is `(InsnKind, count, CoverageGapReason)`:
    // a typed reason that documents *why* the gap is intentional. CI
    // fails if any decoder-only `InsnKind` lacks an entry, so a
    // newly-added decoder variant or accidentally-shrunk spec coverage
    // is surfaced rather than silently absorbed.
    //
    // Order matches the `InsnKind` enum declaration (which is what
    // `BTreeMap<InsnKind, _>` iterates in via the derived `Ord`).
    //
    // Closed gaps (history):
    //   - Cpsid / Cpsie : closed by widening AIF mask to 4-bit operand
    //                     in `system_hint.rs`.
    //   - Nop reserved  : closed by `NOP_RESERVED` covering the 251
    //                     catch-all hint encodings in 0xBF00..0xBFFF.
    let expected: &[(InsnKind, usize, CoverageGapReason)] = &[
        (
            InsnKind::AddRegHigh,
            87,
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd|Rm" },
        ),
        (
            InsnKind::CmpRegHigh,
            87,
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd|Rm" },
        ),
        (
            InsnKind::MovRegHigh,
            87,
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd|Rm" },
        ),
        (
            InsnKind::Bx,
            115,
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
        ),
        (
            InsnKind::Blx,
            115,
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
        ),
        (
            InsnKind::Push,
            1,
            CoverageGapReason::EmptyRegisterListExcluded,
        ),
        (
            InsnKind::Pop,
            1,
            CoverageGapReason::EmptyRegisterListExcluded,
        ),
        (
            InsnKind::Stm,
            8,
            CoverageGapReason::EmptyRegisterListExcluded,
        ),
        (
            InsnKind::Ldm,
            8,
            CoverageGapReason::EmptyRegisterListExcluded,
        ),
        (InsnKind::Svc, 256, CoverageGapReason::ExecuteUnimplemented),
        (
            InsnKind::Breakpoint,
            256,
            CoverageGapReason::ExecuteUnimplemented,
        ),
        (InsnKind::Wfi, 1, CoverageGapReason::ExecuteUnimplemented),
    ];
    let actual: Vec<(InsnKind, usize)> = by_kind.iter().map(|(k, v)| (*k, *v)).collect();
    let expected_kinds: Vec<(InsnKind, usize)> =
        expected.iter().map(|(k, c, _)| (*k, *c)).collect();
    let total_actual: usize = actual.iter().map(|(_, c)| c).sum();
    let total_expected: usize = expected_kinds.iter().map(|(_, c)| c).sum();

    if actual != expected_kinds {
        eprintln!("Decoder-only coverage gap drifted from snapshot.");
        eprintln!("  expected total: {total_expected} words");
        eprintln!("  actual   total: {total_actual} words");
        eprintln!("  expected: {expected:?}");
        eprintln!("  actual  : {actual:?}");
        panic!(
            "Decoder-only snapshot mismatch. If a spec coverage gap was \
             intentionally closed, update the `expected` table in \
             `decoder_match_diff.rs::match_word_agrees_with_decoder_on_thumb16`."
        );
    }
}

/// Benchmark: full 65536-word sweep, linear scan vs lookup table.
///
/// Linear: ~78 mask-checks per word (size of spec set).
/// Lookup: one array index per word (after one-time table build).
#[test]
#[ignore = "benchmark, run with --ignored"]
fn bench_match_word_vs_lookup_table() {
    let specs = all_rp2040_specs();

    // Warmup
    let mut warm: u64 = 0;
    for hw in 0u32..=0x0FFF {
        if match_word(hw, specs).is_some() {
            warm += 1;
        }
    }
    println!("warmup hits: {warm}");

    // Linear scan
    let t0 = Instant::now();
    let mut linear_hits: u64 = 0;
    for hw in 0u32..=0xFFFF {
        if match_word(hw, specs).is_some() {
            linear_hits += 1;
        }
    }
    let linear = t0.elapsed();
    println!(
        "linear: {} words, {} hits, {:.2}ms total, {:.0}ns/word",
        65536u32,
        linear_hits,
        linear.as_secs_f64() * 1000.0,
        linear.as_nanos() as f64 / 65536.0
    );

    // Build table
    let t0 = Instant::now();
    let table = ThumbLookupTable::build(specs);
    let build = t0.elapsed();
    println!("table build: {:.2}ms", build.as_secs_f64() * 1000.0);

    // Table lookup
    let t0 = Instant::now();
    let mut table_hits: u64 = 0;
    for hw in 0u16..=0xFFFF {
        if table.lookup(hw).is_some() {
            table_hits += 1;
        }
    }
    let lookup = t0.elapsed();
    println!(
        "lookup: {} words, {} hits, {:.2}ms total, {:.1}ns/word",
        65536u32,
        table_hits,
        lookup.as_secs_f64() * 1000.0,
        lookup.as_nanos() as f64 / 65536.0
    );

    println!(
        "speedup: {:.1}x",
        linear.as_nanos() as f64 / lookup.as_nanos() as f64
    );

    assert_eq!(
        linear_hits, table_hits,
        "linear and lookup must agree on hit count"
    );
}

/// Load-bearing check on `CoverageGapReason` annotations: every annotation
/// must correspond to a real narrowing in the spec it decorates.
///
/// Without this, annotations could drift silently (e.g. someone widens
/// `Rm` from `max=12` back to `max=15` while leaving the
/// `RegisterDomainNarrowing` annotation in place — the docstring becomes
/// a lie).
///
/// Rules per variant:
///   - `RegisterDomainNarrowing { operand }`: the named operand must exist,
///     be a `Register`, and have `max < 15`. Otherwise no narrowing happens
///     and the annotation is a lie.
///   - `SeededThumbTarget { operand }`: the named operand must exist on
///     the spec. The seed lives in the `setup` fn (opaque to us), so this
///     test only checks the structural prerequisite.
///   - `ExecuteUnimplemented` / `EmptyRegisterListExcluded`: free-form on
///     `MatchEntry` (no spec-side check needed).
#[test]
fn annotations_match_spec_constraints() {
    for entry in ALL_RP2040_SPECS {
        for ann in entry.annotations {
            match ann {
                CoverageGapReason::RegisterDomainNarrowing { operand } => {
                    let def = entry
                        .spec
                        .operands
                        .iter()
                        .find(|o| o.name == *operand)
                        .unwrap_or_else(|| {
                            panic!(
                                "spec {:?} has RegisterDomainNarrowing for unknown operand {:?}",
                                entry.spec.name, operand
                            )
                        });
                    match def.kind {
                        OperandKind::Register { max } => {
                            assert!(
                                max < 15,
                                "spec {:?} annotation RegisterDomainNarrowing {{ operand: {:?} }} \
                                 is a lie — operand has max={} (no narrowing). \
                                 Either remove the annotation or restore the narrowing.",
                                entry.spec.name,
                                operand,
                                max
                            );
                        }
                        ref other => panic!(
                            "spec {:?} annotation RegisterDomainNarrowing for {:?} but operand kind is {:?}",
                            entry.spec.name, operand, other
                        ),
                    }
                }
                CoverageGapReason::SeededThumbTarget { operand } => {
                    assert!(
                        entry.spec.operands.iter().any(|o| o.name == *operand),
                        "spec {:?} has SeededThumbTarget for unknown operand {:?}",
                        entry.spec.name,
                        operand
                    );
                }
                CoverageGapReason::ExecuteUnimplemented
                | CoverageGapReason::EmptyRegisterListExcluded => {}
            }
        }
    }
}

/// Sanity: lookup table agrees with linear scan on every word.
#[test]
fn lookup_table_matches_linear_scan() {
    let specs = all_rp2040_specs();
    let table = ThumbLookupTable::build(specs);

    for hw in 0u16..=0xFFFF {
        let linear = match_word(hw as u32, specs).map(|m| m.spec.name);
        let table_match = table.lookup(hw).map(|m| m.spec.name);
        assert_eq!(linear, table_match, "mismatch at word {hw:#06x}");
    }
}
