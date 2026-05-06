//! CI gate: run `validate_match_set` over the full ATmega328P spec set
//! and assert zero matcher-visible ambiguity.
//!
//! Mirrors `soc/rp2350/tests/decoder_match_full.rs` for the AVR ISA.
//! The validator's disjoint-domain reasoning works on AVR's
//! split-bit-field encodings (e.g. ADD's Rd at `[bit 9, bits 3:0]`)
//! the same way it does on Thumb, since the matcher derives the
//! mask/pattern purely from `OperandField::bits` ranges.

use essiun_atmega328p::cpu::decode::{DecodedInsn, InsnKind, decode};
use essiun_atmega328p::isa_spec::*;
use essiun_core::isa_spec::matcher::{
    CoverageGapReason, MatchEntry, match_entry, match_entry_annotated, match_word,
    validate_match_set, verify_match_entry_annotations,
};

/// Shared annotation used by all indirect-pointer load/store specs:
/// `d` is narrowed to R0..R25 (excludes R26..R31 which contain X/Y/Z
/// pointer registers themselves, avoiding aliasing).
const PTR_LDST_ANNOTATIONS: &[CoverageGapReason] =
    &[CoverageGapReason::RegisterDomainNarrowing { operand: "d" }];

/// Convenience constructor for the LD/ST pointer specs that share
/// the same `d` narrowing.
const fn avr_ld_st_pointer_entry(
    spec: &'static essiun_core::isa_spec::InstructionSpec<AvrTestState>,
) -> MatchEntry<AvrTestState> {
    match_entry_annotated(spec, PTR_LDST_ANNOTATIONS)
}

const ALL_AVR_SPECS: &[MatchEntry<AvrTestState>] = &[
    match_entry(&AVR_LPM),
    match_entry(&AVR_LPMZ),
    // R30/R31 = Z itself, so writing back to them is excluded.
    match_entry_annotated(
        &AVR_LPMZINC,
        &[CoverageGapReason::RegisterDomainNarrowing { operand: "d" }],
    ),
    // BSET/BCLR: decoder mask 0xFE0F treats bit 8 as don't-care, but
    // the ISA reference fixes bit 8 = 0 for these mnemonics. Same
    // decoder-permissive-on-reserved-bit pattern as BLD/BST/SBRC/SBRS.
    match_entry_annotated(
        &AVR_BSET,
        &[CoverageGapReason::DecoderPermissive { reserved_bit: 8 }],
    ),
    match_entry_annotated(
        &AVR_BCLR,
        &[CoverageGapReason::DecoderPermissive { reserved_bit: 8 }],
    ),
    // BLD/BST: the decoder accepts encoding bit 3 = 0 *or* 1 as
    // BLD/BST (its mask treats bit 3 as don't-care), but the ISA
    // reference fixes bit 3 = 0. Decoder-side permissiveness on a
    // reserved bit; the spec is correct.
    match_entry_annotated(
        &AVR_BLD,
        &[CoverageGapReason::DecoderPermissive { reserved_bit: 3 }],
    ),
    match_entry_annotated(
        &AVR_BST,
        &[CoverageGapReason::DecoderPermissive { reserved_bit: 3 }],
    ),
    match_entry(&AVR_RJMP),
    match_entry(&AVR_RCALL),
    match_entry(&AVR_RET),
    match_entry(&AVR_RETI),
    match_entry(&AVR_IJMP),
    match_entry(&AVR_ICALL),
    match_entry(&AVR_JMP),
    match_entry(&AVR_CALL),
    match_entry(&AVR_CPSE),
    // SBRC/SBRS: same decoder-permissive bit-3 pattern as BLD/BST.
    match_entry_annotated(
        &AVR_SBRC,
        &[CoverageGapReason::DecoderPermissive { reserved_bit: 3 }],
    ),
    match_entry_annotated(
        &AVR_SBRS,
        &[CoverageGapReason::DecoderPermissive { reserved_bit: 3 }],
    ),
    match_entry(&AVR_SBIC),
    match_entry(&AVR_SBIS),
    match_entry(&AVR_MOVW),
    // IN excludes I/O addresses 61..=63 (SPL/SPH/SREG) for
    // property-test correctness.
    match_entry_annotated(
        &AVR_IN,
        &[CoverageGapReason::ImmediateRangeNarrowing { operand: "a" }],
    ),
    // OUT excludes I/O addresses 0..=15 (PINx side effects) and
    // 61..=63 (SPL/SPH/SREG) for property-test correctness.
    match_entry_annotated(
        &AVR_OUT,
        &[CoverageGapReason::ImmediateRangeNarrowing { operand: "a" }],
    ),
    match_entry(&AVR_CBI),
    match_entry(&AVR_SBI),
    // MUL: d/r ∈ [2, 31] excludes R0/R1 (the implicit destination
    // register pair), avoiding destructive-output semantics.
    match_entry_annotated(
        &AVR_MUL,
        &[
            CoverageGapReason::ImmediateRangeNarrowing { operand: "d" },
            CoverageGapReason::ImmediateRangeNarrowing { operand: "r" },
        ],
    ),
    match_entry(&AVR_MULS),
    match_entry(&AVR_MULSU),
    match_entry(&AVR_FMUL),
    match_entry(&AVR_FMULS),
    match_entry(&AVR_FMULSU),
    match_entry(&AVR_NOP),
    match_entry(&AVR_SLEEP),
    match_entry(&AVR_WDR),
    match_entry(&AVR_BREAK),
    // Arithmetic (register form)
    match_entry(&AVR_ADD),
    match_entry(&AVR_ADC),
    match_entry(&AVR_SUB),
    match_entry(&AVR_SBC),
    // Logic (register form)
    match_entry(&AVR_AND),
    match_entry(&AVR_OR),
    match_entry(&AVR_EOR),
    // Compare
    match_entry(&AVR_CP),
    match_entry(&AVR_CPC),
    // Mov
    match_entry(&AVR_MOV),
    // Immediate-form arithmetic / logic / compare
    match_entry(&AVR_SUBI),
    match_entry(&AVR_SBCI),
    match_entry(&AVR_ANDI),
    match_entry(&AVR_ORI),
    match_entry(&AVR_CPI),
    match_entry(&AVR_LDI),
    // Word-arithmetic
    match_entry(&AVR_ADIW),
    match_entry(&AVR_SBIW),
    // Unary (Rd-only)
    match_entry(&AVR_INC),
    match_entry(&AVR_DEC),
    match_entry(&AVR_NEG),
    match_entry(&AVR_COM),
    match_entry(&AVR_SWAP),
    match_entry(&AVR_ASR),
    match_entry(&AVR_LSR),
    match_entry(&AVR_ROR),
    // Conditional branches
    match_entry(&AVR_BRBS),
    match_entry(&AVR_BRBC),
    // Stack
    match_entry(&AVR_PUSH),
    match_entry(&AVR_POP),
    // Indirect load/store (single-word forms). All share `d` narrowed
    // to R0..R25 (excludes R26..R31 which contain X/Y/Z pointer regs
    // themselves, avoiding aliasing).
    avr_ld_st_pointer_entry(&AVR_LD_X),
    avr_ld_st_pointer_entry(&AVR_LD_X_INC),
    avr_ld_st_pointer_entry(&AVR_LD_X_DEC),
    avr_ld_st_pointer_entry(&AVR_LD_Y_INC),
    avr_ld_st_pointer_entry(&AVR_LD_Y_DEC),
    avr_ld_st_pointer_entry(&AVR_LDD_Y),
    avr_ld_st_pointer_entry(&AVR_LD_Z_INC),
    avr_ld_st_pointer_entry(&AVR_LD_Z_DEC),
    avr_ld_st_pointer_entry(&AVR_LDD_Z),
    avr_ld_st_pointer_entry(&AVR_ST_X),
    avr_ld_st_pointer_entry(&AVR_ST_X_INC),
    avr_ld_st_pointer_entry(&AVR_ST_X_DEC),
    avr_ld_st_pointer_entry(&AVR_ST_Y_INC),
    avr_ld_st_pointer_entry(&AVR_ST_Y_DEC),
    avr_ld_st_pointer_entry(&AVR_STD_Y),
    avr_ld_st_pointer_entry(&AVR_ST_Z_INC),
    avr_ld_st_pointer_entry(&AVR_ST_Z_DEC),
    avr_ld_st_pointer_entry(&AVR_STD_Z),
];

#[test]
fn match_set_size_visible() {
    println!("ATmega328P spec count: {}", ALL_AVR_SPECS.len());
    assert!(
        ALL_AVR_SPECS.len() >= 20,
        "expected at least ~20 specs, got {}",
        ALL_AVR_SPECS.len()
    );
}

/// Load-bearing check on `CoverageGapReason` annotations: every
/// annotation must correspond to a real narrowing in the spec it
/// decorates. Mirror of the rp2040 / rp2350 tests of the same name.
#[test]
fn annotations_match_spec_constraints() {
    for entry in ALL_AVR_SPECS {
        if let Err(e) = verify_match_entry_annotations(entry) {
            panic!("spec {:?}: {}", e.spec_name, e.message);
        }
    }
}

#[test]
fn full_match_set_is_unambiguous() {
    let errors = validate_match_set(ALL_AVR_SPECS);
    if errors.is_empty() {
        return;
    }
    eprintln!("Found {} ambiguous AVR spec pairs:", errors.len());
    for e in errors.iter().take(20) {
        eprintln!(
            "  [{}] {} <-> [{}] {} : {}",
            e.a_index, e.a_name, e.b_index, e.b_name, e.message
        );
    }
    if errors.len() > 20 {
        eprintln!("  ... and {} more", errors.len() - 20);
    }
    panic!(
        "ATmega328P spec set has {} ambiguous pairs (matcher-visible).",
        errors.len()
    );
}

/// CI snapshot: the spec-matcher and the hand-written decoder must
/// agree on the entire 16-bit AVR encoding space modulo a fixed,
/// documented gap.
///
/// 32-bit AVR insns (LDS / STS / JMP / CALL) are out of scope here —
/// they need a second word and are not in the matcher's 16-bit-only
/// coverage. Skipped via `decoded.words == 2`.
///
/// Most decoder-only entries are "AVR spec porting in progress": the
/// hand-written PBT in `tests/cpu_pbt.rs` covers many instructions
/// that haven't yet been ported to the `isa_spec` module. When a
/// spec lands and closes a gap, this test fails — refresh the
/// snapshot below and the failure becomes a clean record of
/// porting progress.
#[test]
fn match_word_agrees_with_decoder_on_avr16() {
    let mut spec_only: Vec<u16> = Vec::new();
    let mut by_kind: std::collections::BTreeMap<InsnKind, usize> =
        std::collections::BTreeMap::new();

    for hw in 0u16..=0xFFFF {
        let decoded = decode(hw, 0);
        if decoded.words == 2 {
            continue;
        }
        let is_unknown = matches!(decoded.insn, DecodedInsn::Unknown { .. });
        let matched = match_word(hw as u32, ALL_AVR_SPECS).is_some();

        match (matched, is_unknown) {
            (true, true) => spec_only.push(hw),
            (false, false) => *by_kind.entry(decoded.insn.kind()).or_default() += 1,
            _ => {}
        }
    }

    if !spec_only.is_empty() {
        let preview: Vec<String> = spec_only
            .iter()
            .take(8)
            .map(|w| format!("{w:04X}"))
            .collect();
        panic!(
            "spec matched but decoder Unknown ({} words; first 8: {:?})",
            spec_only.len(),
            preview
        );
    }

    // Order matches the `InsnKind` enum declaration (= `BTreeMap`
    // iteration order). All entries are "spec porting in progress" —
    // the AVR `isa_spec` module has 31 specs, while `tests/cpu_pbt.rs`
    // covers many more instructions in hand-written form.
    // Remaining gaps after porting the macro-defined specs:
    //
    //   Mul (124): d/r ∈ [2,31] in spec, decoder accepts [0,31]² →
    //     destructive-output narrowing (writes go to R1:R0 implicitly).
    //   Sbrc/Sbrs (256 each): decoder is permissive on encoding bit 3
    //     (treats both bit-3=0 and bit-3=1 as same insn); spec mandates
    //     bit-3=0 per ISA reference. Decoder bug, separate fix.
    //   Ld*/St* with Inc/Dec/displacement (varying): not-yet-ported
    //     post-inc / pre-dec / displacement spec variants.
    //   LpmZInc (2): partially-ported.
    //   In/Out (96/608): partial coverage (operand range narrowing).
    //   Bst/Bld (256 each): partial coverage.
    //   Bset/Bclr (6/4): partial coverage.
    let expected: &[(InsnKind, usize)] = &[
        (InsnKind::Mul, 124),
        (InsnKind::Sbrc, 256),
        (InsnKind::Sbrs, 256),
        (InsnKind::LdX, 6),
        (InsnKind::LdXInc, 6),
        (InsnKind::LdXDec, 6),
        (InsnKind::LdYInc, 6),
        (InsnKind::LdYDec, 6),
        (InsnKind::LddY, 384),
        (InsnKind::LdZInc, 6),
        (InsnKind::LdZDec, 6),
        (InsnKind::LddZ, 384),
        (InsnKind::StX, 6),
        (InsnKind::StXInc, 6),
        (InsnKind::StXDec, 6),
        (InsnKind::StYInc, 6),
        (InsnKind::StYDec, 6),
        (InsnKind::StdY, 384),
        (InsnKind::StZInc, 6),
        (InsnKind::StZDec, 6),
        (InsnKind::StdZ, 384),
        (InsnKind::LpmZInc, 2),
        (InsnKind::In, 96),
        (InsnKind::Out, 608),
        (InsnKind::Bst, 256),
        (InsnKind::Bld, 256),
        (InsnKind::Bset, 6),
        (InsnKind::Bclr, 4),
    ];
    let actual: Vec<(InsnKind, usize)> = by_kind.iter().map(|(k, v)| (*k, *v)).collect();
    let total_actual: usize = actual.iter().map(|(_, c)| c).sum();
    let total_expected: usize = expected.iter().map(|(_, c)| c).sum();

    if actual != expected {
        eprintln!("AVR decoder-only snapshot drifted.");
        eprintln!(
            "  expected total: {total_expected} words across {} kinds",
            expected.len()
        );
        eprintln!(
            "  actual   total: {total_actual} words across {} kinds",
            actual.len()
        );
        eprintln!("  expected: {expected:?}");
        eprintln!("  actual  : {actual:?}");
        panic!(
            "AVR decoder-only snapshot mismatch. If a spec coverage gap \
             closed (or a new decoder variant landed), update the `expected` \
             table in `decoder_match_full.rs::match_word_agrees_with_decoder_on_avr16`."
        );
    }
}
