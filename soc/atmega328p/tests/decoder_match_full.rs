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
use essiun_core::isa_spec::matcher::{MatchEntry, match_entry, match_word, validate_match_set};

const ALL_AVR_SPECS: &[MatchEntry<AvrTestState>] = &[
    match_entry(&AVR_LPM),
    match_entry(&AVR_LPMZ),
    match_entry(&AVR_LPMZINC),
    match_entry(&AVR_BSET),
    match_entry(&AVR_BCLR),
    match_entry(&AVR_BLD),
    match_entry(&AVR_BST),
    match_entry(&AVR_RJMP),
    match_entry(&AVR_RCALL),
    match_entry(&AVR_RET),
    match_entry(&AVR_RETI),
    match_entry(&AVR_IJMP),
    match_entry(&AVR_ICALL),
    match_entry(&AVR_JMP),
    match_entry(&AVR_CALL),
    match_entry(&AVR_CPSE),
    match_entry(&AVR_SBRC),
    match_entry(&AVR_SBRS),
    match_entry(&AVR_SBIC),
    match_entry(&AVR_SBIS),
    match_entry(&AVR_MOVW),
    match_entry(&AVR_IN),
    match_entry(&AVR_OUT),
    match_entry(&AVR_CBI),
    match_entry(&AVR_SBI),
    match_entry(&AVR_MUL),
    match_entry(&AVR_MULS),
    match_entry(&AVR_MULSU),
    match_entry(&AVR_FMUL),
    match_entry(&AVR_FMULS),
    match_entry(&AVR_FMULSU),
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
    let expected: &[(InsnKind, usize)] = &[
        (InsnKind::Add, 1024),
        (InsnKind::Adc, 1024),
        (InsnKind::Sub, 1024),
        (InsnKind::Sbc, 1024),
        (InsnKind::Mul, 124),
        (InsnKind::Subi, 4096),
        (InsnKind::Sbci, 4096),
        (InsnKind::Andi, 4096),
        (InsnKind::Ori, 4096),
        (InsnKind::Cp, 1024),
        (InsnKind::Cpc, 1024),
        (InsnKind::Cpi, 4096),
        (InsnKind::Inc, 32),
        (InsnKind::Dec, 32),
        (InsnKind::Neg, 32),
        (InsnKind::Com, 32),
        (InsnKind::Adiw, 256),
        (InsnKind::Sbiw, 256),
        (InsnKind::And, 1024),
        (InsnKind::Or, 1024),
        (InsnKind::Eor, 1024),
        (InsnKind::Lsr, 32),
        (InsnKind::Asr, 32),
        (InsnKind::Ror, 32),
        (InsnKind::Swap, 32),
        (InsnKind::Brbs, 1024),
        (InsnKind::Brbc, 1024),
        (InsnKind::Sbrc, 256),
        (InsnKind::Sbrs, 256),
        (InsnKind::Mov, 1024),
        (InsnKind::Ldi, 4096),
        (InsnKind::LdX, 32),
        (InsnKind::LdXInc, 32),
        (InsnKind::LdXDec, 32),
        (InsnKind::LdYInc, 32),
        (InsnKind::LdYDec, 32),
        (InsnKind::LddY, 2048),
        (InsnKind::LdZInc, 32),
        (InsnKind::LdZDec, 32),
        (InsnKind::LddZ, 2048),
        (InsnKind::StX, 32),
        (InsnKind::StXInc, 32),
        (InsnKind::StXDec, 32),
        (InsnKind::StYInc, 32),
        (InsnKind::StYDec, 32),
        (InsnKind::StdY, 2048),
        (InsnKind::StZInc, 32),
        (InsnKind::StZDec, 32),
        (InsnKind::StdZ, 2048),
        (InsnKind::LpmZInc, 2),
        (InsnKind::Push, 32),
        (InsnKind::Pop, 32),
        (InsnKind::In, 96),
        (InsnKind::Out, 608),
        (InsnKind::Bst, 256),
        (InsnKind::Bld, 256),
        (InsnKind::Bset, 6),
        (InsnKind::Bclr, 4),
        (InsnKind::Nop, 1),
        (InsnKind::Sleep, 1),
        (InsnKind::Wdr, 1),
        (InsnKind::Break, 1),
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
