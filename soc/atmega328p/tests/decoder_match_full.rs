//! CI gate: run `validate_match_set` over the full ATmega328P spec set
//! and assert zero matcher-visible ambiguity.
//!
//! Mirrors `soc/rp2350/tests/decoder_match_full.rs` for the AVR ISA.
//! The validator's disjoint-domain reasoning works on AVR's
//! split-bit-field encodings (e.g. ADD's Rd at `[bit 9, bits 3:0]`)
//! the same way it does on Thumb, since the matcher derives the
//! mask/pattern purely from `OperandField::bits` ranges.

use essiun_atmega328p::isa_spec::*;
use essiun_core::isa_spec::matcher::{MatchEntry, match_entry, validate_match_set};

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
