//! PoC for the spec-derived encoding matcher (Phase S-2 "level 1").
//!
//! Goals:
//! 1. Demonstrate that `match_word` recovers the right `InstructionSpec`
//!    from a randomly assembled encoding for a small spec set.
//! 2. Demonstrate that `validate_match_set` detects ambiguity when
//!    overlapping specs are unguarded (e.g. CMP_IMM_W vs CMP_IMM_W_ROT
//!    share base + field layout, only the imm12 domain differs).
//!
//! Out of scope for this PoC:
//! - Full diff against `decode_one()` (next step).
//! - Coverage across all 200+ RP2350 specs (next step).

use essiun_core::isa_spec::matcher::{
    MatchEntry, match_entry, match_entry_with_guard, match_word, validate_match_set,
};
use essiun_rp2350::isa_spec::{
    ADD_W, ADD_W_LSL, CMP_IMM_W, CMP_IMM_W_ROT, MOV_IMM_W, MOV_IMM_W_ROT, SUBS_W,
};

/// Spec set that exposes the "operand-domain partition" challenge.
const POC_SPECS: &[MatchEntry<essiun_rp2350::cpu::state::CpuState>] = &[
    // ADDS / SUBS distinguished by op4 bits — no guard needed.
    match_entry(&ADD_W),
    match_entry(&SUBS_W),
    // ADD_W_LSL shares base with ADD_W. ADD_W has imm5 baked at 0
    // (more specific); ADD_W_LSL must restrict to imm5 >= 1 to claim
    // the non-zero shift space exclusively.
    match_entry_with_guard(&ADD_W_LSL, |ops: &[u64]| ops[3] >= 1),
    // CMP_IMM_W and CMP_IMM_W_ROT: same base, same field layout,
    // partitioned only by imm12 domain.
    match_entry_with_guard(&CMP_IMM_W, |ops: &[u64]| ops[1] <= 0x3FF),
    match_entry_with_guard(&CMP_IMM_W_ROT, |ops: &[u64]| ops[1] >= 0x400),
    // MOV_IMM_W and MOV_IMM_W_ROT: same base, partitioned by imm12.
    match_entry_with_guard(&MOV_IMM_W, |ops: &[u64]| ops[1] <= 0x3FF),
    match_entry_with_guard(&MOV_IMM_W_ROT, |ops: &[u64]| ops[1] >= 0x400),
];

/// The PoC set is internally consistent — `validate_match_set` reports
/// no ambiguous pairs.
#[test]
fn match_set_is_unambiguous() {
    let errors = validate_match_set(POC_SPECS);
    assert!(
        errors.is_empty(),
        "expected no ambiguous pairs, got: {errors:#?}"
    );
}

/// `OperandKind` range partition is recognised by `validate_match_set`
/// without needing an explicit `match_guard`.
///
/// CMP_IMM_W (imm12 ∈ 0..=0x3FF) and CMP_IMM_W_ROT (imm12 ∈ 0x400..=0xFFF)
/// share base + field layout but partition the encoding by operand
/// domain. Because the runtime matcher rejects out-of-range operand
/// values via `operand_values_in_domain`, the partition is enforced at
/// the spec level — no guard is required and the validator should not
/// flag it as ambiguous.
#[test]
fn operand_domain_partition_is_unambiguous_without_guards() {
    let pair: &[MatchEntry<essiun_rp2350::cpu::state::CpuState>] =
        &[match_entry(&CMP_IMM_W), match_entry(&CMP_IMM_W_ROT)];
    let errors = validate_match_set(pair);
    assert!(
        errors.is_empty(),
        "expected no ambiguities (OperandKind ranges are disjoint), got: {errors:#?}"
    );
}

/// Round-trip: assemble an `ADD.W` encoding from operand values, run it
/// through `match_word`, and confirm we recovered the same operand
/// values and the right spec.
#[test]
fn add_w_round_trip() {
    // ADD.W Rd=2, Rn=5, Rm=7 (no shift)
    // base = 0x0000_EB00, Rn at u32[3:0], Rd at u32[27:24], Rm at u32[19:16]
    let rd = 2u32;
    let rn = 5u32;
    let rm = 7u32;
    let word = 0x0000_EB00 | (rd << 24) | (rm << 16) | rn;

    let matched = match_word(word, POC_SPECS).expect("ADD.W should match");
    assert_eq!(matched.spec.name, ADD_W.name);
    assert_eq!(matched.operand_values[0], rd as u64); // Rd
    assert_eq!(matched.operand_values[1], rn as u64); // Rn
    assert_eq!(matched.operand_values[2], rm as u64); // Rm
}

/// Round-trip: a CMP.W with imm12 in the byte-rep domain matches
/// `CMP_IMM_W`, not `CMP_IMM_W_ROT`.
#[test]
fn cmp_imm_w_byterep_chooses_byte_rep_spec() {
    // CMP.W Rn=4, imm12=0x0FF (in byte-rep domain 0..=0x3FF)
    // base = 0x0F00_F1B0
    // imm12 spread: bit 10 (i), bits 28..30 (imm3), bits 16..23 (imm8)
    // For imm12=0xFF: i=0, imm3=0, imm8=0xFF → bits 16..23 = 0xFF
    let word = 0x0F00_F1B0 | (0xFF << 16) | 4u32; // Rn=4
    let matched = match_word(word, POC_SPECS).expect("CMP.W byte-rep should match");
    assert_eq!(
        matched.spec.name, CMP_IMM_W.name,
        "imm12=0xFF should select byte-rep spec, got {}",
        matched.spec.name
    );
}

/// Round-trip: a CMP.W with imm12 in the rotation domain (>= 0x400)
/// matches `CMP_IMM_W_ROT`.
#[test]
fn cmp_imm_w_rotation_chooses_rot_spec() {
    // imm12 = 0x500 = 0b0101_0000_0000
    //   bit 11 = 0 → i = 0 (u32[10] = 0)
    //   bits 10:8 = 0b101 → imm3 = 5 (u32[30:28] = 5)
    //   bits 7:0 = 0 → imm8 = 0 (u32[23:16] = 0)
    // imm12_value reconstructed (MSB-first concat): i:imm3:imm8 = 0:101:0000_0000 = 0x500
    let imm3: u32 = 5;
    let word = 0x0F00_F1B0 | (imm3 << 28) | 4u32; // Rn=4, i=0, imm3=5, imm8=0
    let matched = match_word(word, POC_SPECS).expect("CMP.W rotation should match");
    assert_eq!(
        matched.spec.name, CMP_IMM_W_ROT.name,
        "imm12=0x500 should select rotation spec, got {}",
        matched.spec.name
    );
}
