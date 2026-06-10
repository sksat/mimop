//! Phase S-2 PoC: drive the RP2350 Thumb-16 `UXTB Rd, Rm`
//! [`InstructionSpec`] through the proptest runner.
//!
//! Pair with [`soc/rp2040/tests/isa_spec_runner.rs`]: same runner, same
//! `InstructionSpec<S>` shape, different ISA (Cortex-M33 vs M0+). The
//! purpose is to prove that the Layer 1 runner built in S-1 transfers
//! cleanly to a second ARM variant without any runner-side changes.
//!
//! UXTB is deliberately simple (no flag updates, no bus access) so the
//! test isolates the IR + runner plumbing from instruction-specific
//! edge cases.
//!
//! # Why there is no drift guard here (unlike AVR ADD)
//!
//! The AVR sibling test (`soc/atmega328p/tests/isa_spec_runner.rs`) has
//! a 1024-combination drift guard because `setup_avr_add` hand-assembles
//! the instruction word into `state.flash[0..2]` in parallel with the
//! runner's MockBus-side assembly, creating two independent sources of
//! truth that must stay aligned. UXTB's setup does no such hand-encoding:
//! `execute_one` fetches the instruction bytes directly from MockBus,
//! where the runner's `write_instruction_word` already put them. Single
//! source of truth, no drift possible.

use essiun_core::isa_spec::spec_validator;
use essiun_rp2350::cpu::state::CpuState;
use essiun_rp2350::isa_spec::{
    ADC_IMM_W, ADC_IMM_W_ROT, ADC_W, ADC_W_ASR, ADC_W_LSL, ADC_W_LSR, ADC_W_ROR, ADCS, ADCS_IMM_W,
    ADCS_IMM_W_ROT, ADCS_W, ADCS_W_ASR, ADCS_W_LSL, ADCS_W_LSR, ADCS_W_ROR, ADD_IMM_W,
    ADD_IMM_W_ROT, ADD_REG_HIGH, ADD_SP_IMM8, ADD_W, ADD_W_ASR, ADD_W_LSL, ADD_W_LSR, ADD_W_ROR,
    ADDS_IMM_W, ADDS_IMM_W_ROT, ADDS_IMM3, ADDS_IMM8, ADDS_REG3, ADDS_W, ADDS_W_ASR, ADDS_W_LSL,
    ADDS_W_LSR, ADDS_W_ROR, ADDW, ADJUST_SP_ADD, ADJUST_SP_SUB, ADR, AND_IMM_W, AND_IMM_W_ROT,
    AND_W, AND_W_ASR, AND_W_LSL, AND_W_LSR, AND_W_ROR, ANDS, ANDS_IMM_W, ANDS_IMM_W_ROT, ANDS_W,
    ANDS_W_ASR, ANDS_W_LSL, ANDS_W_LSR, ANDS_W_ROR, ASR_W_IMM, ASRS, ASRS_IMM5, ASRS_W_IMM, B_COND,
    B_COND_W, B_UNCOND, B_W, BFC, BFI, BIC_IMM_W, BIC_IMM_W_ROT, BIC_W, BIC_W_ASR, BIC_W_LSL,
    BIC_W_LSR, BIC_W_ROR, BICS, BICS_IMM_W, BICS_IMM_W_ROT, BICS_W, BICS_W_ASR, BICS_W_LSL,
    BICS_W_LSR, BICS_W_ROR, BL, BLX, BX, CBNZ, CBZ, CMN, CMN_IMM_W, CMN_IMM_W_ROT, CMN_W,
    CMN_W_ASR, CMN_W_LSL, CMN_W_LSR, CMN_W_ROR, CMP_IMM_W, CMP_IMM_W_ROT, CMP_IMM8, CMP_REG,
    CMP_REG_HIGH, CMP_W, CMP_W_ASR, CMP_W_LSL, CMP_W_LSR, CMP_W_ROR, CPSID, CPSIE, DMB, DSB,
    EOR_IMM_W, EOR_IMM_W_ROT, EOR_W, EOR_W_ASR, EOR_W_LSL, EOR_W_LSR, EOR_W_ROR, EORS, EORS_IMM_W,
    EORS_IMM_W_ROT, EORS_W, EORS_W_ASR, EORS_W_LSL, EORS_W_LSR, EORS_W_ROR, ISB, LDM, LDR_IMM5,
    LDR_LITERAL, LDR_LITERAL_W, LDR_NEG_POST_W, LDR_NEG_PRE_W, LDR_NEG_W, LDR_POST_W, LDR_PRE_W,
    LDR_REG, LDR_REG_W, LDR_SP_IMM8, LDR_W, LDRB_IMM5, LDRB_LITERAL_W, LDRB_NEG_POST_W,
    LDRB_NEG_PRE_W, LDRB_NEG_W, LDRB_POST_W, LDRB_PRE_W, LDRB_REG, LDRB_REG_W, LDRB_W, LDRBT,
    LDRH_IMM5, LDRH_LITERAL_W, LDRH_NEG_POST_W, LDRH_NEG_PRE_W, LDRH_NEG_W, LDRH_POST_W,
    LDRH_PRE_W, LDRH_REG, LDRH_REG_W, LDRH_W, LDRHT, LDRSB_LITERAL_W, LDRSB_NEG_POST_W,
    LDRSB_NEG_PRE_W, LDRSB_NEG_W, LDRSB_POST_W, LDRSB_PRE_W, LDRSB_REG, LDRSB_REG_W, LDRSB_W,
    LDRSBT, LDRSH_LITERAL_W, LDRSH_NEG_POST_W, LDRSH_NEG_PRE_W, LDRSH_NEG_W, LDRSH_POST_W,
    LDRSH_PRE_W, LDRSH_REG, LDRSH_REG_W, LDRSH_W, LDRSHT, LDRT, LSL_W_IMM, LSLS, LSLS_IMM5,
    LSLS_W_IMM, LSR_W_IMM, LSRS, LSRS_IMM5, LSRS_W_IMM, MOV_IMM_W, MOV_IMM_W_ROT, MOV_REG_HIGH,
    MOV_W, MOVS_IMM_W, MOVS_IMM_W_ROT, MOVS_IMM8, MOVS_W, MOVT, MOVW, MRS_APSR, MRS_CONTROL,
    MRS_EPSR, MRS_IPSR, MRS_MSP, MRS_PRIMASK, MRS_PSP, MRS_XPSR, MSR_APSR, MSR_CONTROL, MSR_MSP,
    MSR_PRIMASK, MSR_PSP, MSR_XPSR, MULS, MVN_IMM_W, MVN_IMM_W_ROT, MVN_W, MVN_W_ASR, MVN_W_LSL,
    MVN_W_LSR, MVN_W_ROR, MVNS, MVNS_IMM_W, MVNS_IMM_W_ROT, MVNS_W, MVNS_W_ASR, MVNS_W_LSL,
    MVNS_W_LSR, MVNS_W_ROR, NOP, ORN_IMM_W, ORN_IMM_W_ROT, ORN_W, ORN_W_ASR, ORN_W_LSL, ORN_W_LSR,
    ORN_W_ROR, ORNS_IMM_W, ORNS_IMM_W_ROT, ORNS_W, ORNS_W_ASR, ORNS_W_LSL, ORNS_W_LSR, ORNS_W_ROR,
    ORR_IMM_W, ORR_IMM_W_ROT, ORR_W, ORR_W_ASR, ORR_W_LSL, ORR_W_LSR, ORR_W_ROR, ORRS, ORRS_IMM_W,
    ORRS_IMM_W_ROT, ORRS_W, ORRS_W_ASR, ORRS_W_LSL, ORRS_W_LSR, ORRS_W_ROR, PLD_IMM, PLI_IMM, POP,
    POP_PC, PUSH, PUSH_BUS_PROPERTIES, PUSH_LR, PUSH_LR_BUS_PROPERTIES, REV, REV16, REVSH,
    ROR_W_IMM, RORS, RORS_W_IMM, RSB_IMM_W, RSB_IMM_W_ROT, RSB_W, RSB_W_ASR, RSB_W_LSL, RSB_W_LSR,
    RSB_W_ROR, RSBS, RSBS_IMM_W, RSBS_IMM_W_ROT, RSBS_W, RSBS_W_ASR, RSBS_W_LSL, RSBS_W_LSR,
    RSBS_W_ROR, SBC_IMM_W, SBC_IMM_W_ROT, SBC_W, SBC_W_ASR, SBC_W_LSL, SBC_W_LSR, SBC_W_ROR, SBCS,
    SBCS_IMM_W, SBCS_IMM_W_ROT, SBCS_W, SBCS_W_ASR, SBCS_W_LSL, SBCS_W_LSR, SBCS_W_ROR, SBFX, SDIV,
    SEV, STM, STM_BUS_PROPERTIES, STR_IMM5, STR_IMM5_BUS_PROPERTIES, STR_NEG_POST_W,
    STR_NEG_POST_W_BUS_PROPERTIES, STR_NEG_PRE_W, STR_NEG_PRE_W_BUS_PROPERTIES, STR_NEG_W,
    STR_NEG_W_BUS_PROPERTIES, STR_POST_W, STR_POST_W_BUS_PROPERTIES, STR_PRE_W,
    STR_PRE_W_BUS_PROPERTIES, STR_REG, STR_REG_BUS_PROPERTIES, STR_REG_W, STR_REG_W_BUS_PROPERTIES,
    STR_SP_IMM8, STR_SP_IMM8_BUS_PROPERTIES, STR_W, STR_W_BUS_PROPERTIES, STRB_IMM5,
    STRB_IMM5_BUS_PROPERTIES, STRB_NEG_POST_W, STRB_NEG_POST_W_BUS_PROPERTIES, STRB_NEG_PRE_W,
    STRB_NEG_PRE_W_BUS_PROPERTIES, STRB_NEG_W, STRB_NEG_W_BUS_PROPERTIES, STRB_POST_W,
    STRB_POST_W_BUS_PROPERTIES, STRB_PRE_W, STRB_PRE_W_BUS_PROPERTIES, STRB_REG,
    STRB_REG_BUS_PROPERTIES, STRB_REG_W, STRB_REG_W_BUS_PROPERTIES, STRB_W, STRB_W_BUS_PROPERTIES,
    STRBT, STRBT_BUS_PROPERTIES, STRH_IMM5, STRH_IMM5_BUS_PROPERTIES, STRH_NEG_POST_W,
    STRH_NEG_POST_W_BUS_PROPERTIES, STRH_NEG_PRE_W, STRH_NEG_PRE_W_BUS_PROPERTIES, STRH_NEG_W,
    STRH_NEG_W_BUS_PROPERTIES, STRH_POST_W, STRH_POST_W_BUS_PROPERTIES, STRH_PRE_W,
    STRH_PRE_W_BUS_PROPERTIES, STRH_REG, STRH_REG_BUS_PROPERTIES, STRH_REG_W,
    STRH_REG_W_BUS_PROPERTIES, STRH_W, STRH_W_BUS_PROPERTIES, STRHT, STRHT_BUS_PROPERTIES, STRT,
    STRT_BUS_PROPERTIES, SUB_IMM_W, SUB_IMM_W_ROT, SUB_W, SUB_W_ASR, SUB_W_LSL, SUB_W_LSR,
    SUB_W_ROR, SUBS_IMM_W, SUBS_IMM_W_ROT, SUBS_IMM3, SUBS_IMM8, SUBS_REG3, SUBS_W, SUBS_W_ASR,
    SUBS_W_LSL, SUBS_W_LSR, SUBS_W_ROR, SUBW, SXTB, SXTH, TEQ_IMM_W, TEQ_IMM_W_ROT, TEQ_W,
    TEQ_W_ASR, TEQ_W_LSL, TEQ_W_LSR, TEQ_W_ROR, TST, TST_IMM_W, TST_IMM_W_ROT, TST_W, TST_W_ASR,
    TST_W_LSL, TST_W_LSR, TST_W_ROR, UBFX, UDIV, UXTB, UXTH, WFE, WFI, YIELD,
};
use essiun_testkit::properties::{RUNNER_RAM_BASE, RunConfig, run_with, run_with_bus};

/// Fresh CPU state with PC pointing into the runner's RAM window, SP at
/// the top of the window, and `it_state = 0` (Cortex-M33 IT block
/// inactive — see DESIGN.md §13.7 Exclusion K).
fn init_rp2350_state() -> CpuState {
    let mut s = CpuState::default();
    s.reg.pc = RUNNER_RAM_BASE;
    s.reg.sp_main = RUNNER_RAM_BASE + 0x4000;
    // `it_state` defaults to 0 via `CpuState::default()`, but set it
    // explicitly to make the "Layer 1 runs outside any IT block"
    // contract from DESIGN.md §13.7 visible at the call site.
    s.reg.it_state = 0;
    s
}

#[test]
fn uxtb_spec_validates() {
    let errors = spec_validator::validate(&UXTB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn uxtb_runner_256_cases() {
    run_with(&UXTB, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("UXTB should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// BL label (Thumb-2, T1) — Phase S-2 Step 2 spike
// ---------------------------------------------------------------------------
//
// Exercises the first 32-bit-wide instruction in the Layer 1 IR. Unlike
// UXTB (which fits in a single u16 halfword), BL uses `encoding.width = 4`
// and is written to MockBus as a u32 whose low 16 bits are the first
// halfword (at `pc`) and whose high 16 bits are the second halfword
// (at `pc+2`). This test verifies both that `write_instruction_word`
// lays out the two halfwords correctly and that the runner's MSB-first
// split-field assembler handles the 24-bit encoded immediate spread
// across 5 discontiguous BitRange slices.
//
// The runner drives 256 random 24-bit patterns through the full fetch +
// decode + execute + property-check pipeline, using the reference
// `bl_offset_from_encoded` formula in `soc/rp2350/src/isa_spec.rs` to
// compute the expected PC target.

#[test]
fn bl_spec_validates() {
    let errors = spec_validator::validate(&BL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn bl_runner_256_cases() {
    run_with(&BL, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("BL should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 48 — RP2350 Thumb-16 base ALU (5 specs)
// ---------------------------------------------------------------------------
//
// ADDS / SUBS (3-register) and ANDS / EORS / ORRS (2-register) — base
// Thumb-16 ALU instructions shared between Cortex-M0+ and M33. 256
// cases each.

#[test]
fn rp2350_adds_reg3_spec_validates() {
    let errors = spec_validator::validate(&ADDS_REG3);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adds_reg3_runner_256_cases() {
    run_with(&ADDS_REG3, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADDS_REG3 should pass 256 random iterations");
}

#[test]
fn rp2350_subs_reg3_spec_validates() {
    let errors = spec_validator::validate(&SUBS_REG3);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_subs_reg3_runner_256_cases() {
    run_with(&SUBS_REG3, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SUBS_REG3 should pass 256 random iterations");
}

#[test]
fn rp2350_ands_spec_validates() {
    let errors = spec_validator::validate(&ANDS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ands_runner_256_cases() {
    run_with(&ANDS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ANDS should pass 256 random iterations");
}

#[test]
fn rp2350_eors_spec_validates() {
    let errors = spec_validator::validate(&EORS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eors_runner_256_cases() {
    run_with(&EORS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("EORS should pass 256 random iterations");
}

#[test]
fn rp2350_orrs_spec_validates() {
    let errors = spec_validator::validate(&ORRS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orrs_runner_256_cases() {
    run_with(&ORRS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ORRS should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 61 — RP2350 Thumb-16 shift family + CMP / MOVS imm8
// ---------------------------------------------------------------------------
//
// Six Thumb-16 base specs ported from the RP2040 set:
//   LSLS / LSRS / ASRS / RORS  (register-form shifts, shift_spec! macro)
//   CMP (Thumb-16, 2-register)  (sub-flags only, no register write)
//   MOVS Rd, #imm8              (move immediate, N=0 / Z from imm8)
//
// 256 cases each. Encoding-identical between Cortex-M0+ and M33.

#[test]
fn rp2350_lsls_spec_validates() {
    let errors = spec_validator::validate(&LSLS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_lsls_runner_256_cases() {
    run_with(&LSLS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LSLS should pass 256 random iterations");
}

#[test]
fn rp2350_lsrs_spec_validates() {
    let errors = spec_validator::validate(&LSRS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_lsrs_runner_256_cases() {
    run_with(&LSRS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LSRS should pass 256 random iterations");
}

#[test]
fn rp2350_asrs_spec_validates() {
    let errors = spec_validator::validate(&ASRS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_asrs_runner_256_cases() {
    run_with(&ASRS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ASRS should pass 256 random iterations");
}

#[test]
fn rp2350_rors_spec_validates() {
    let errors = spec_validator::validate(&RORS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rors_runner_256_cases() {
    run_with(&RORS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("RORS should pass 256 random iterations");
}

#[test]
fn rp2350_cmp_reg_spec_validates() {
    let errors = spec_validator::validate(&CMP_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_reg_runner_256_cases() {
    run_with(&CMP_REG, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("CMP_REG should pass 256 random iterations");
}

#[test]
fn rp2350_movs_imm8_spec_validates() {
    let errors = spec_validator::validate(&MOVS_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_movs_imm8_runner_256_cases() {
    run_with(&MOVS_IMM8, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MOVS_IMM8 should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 62 — RP2350 add/sub imm + CMP imm8 + TST (6 specs)
// ---------------------------------------------------------------------------

#[test]
fn rp2350_adds_imm3_spec_validates() {
    let errors = spec_validator::validate(&ADDS_IMM3);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adds_imm3_runner_256_cases() {
    run_with(&ADDS_IMM3, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADDS_IMM3 should pass 256 random iterations");
}

#[test]
fn rp2350_subs_imm3_spec_validates() {
    let errors = spec_validator::validate(&SUBS_IMM3);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_subs_imm3_runner_256_cases() {
    run_with(&SUBS_IMM3, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SUBS_IMM3 should pass 256 random iterations");
}

#[test]
fn rp2350_adds_imm8_spec_validates() {
    let errors = spec_validator::validate(&ADDS_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adds_imm8_runner_256_cases() {
    run_with(&ADDS_IMM8, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADDS_IMM8 should pass 256 random iterations");
}

#[test]
fn rp2350_subs_imm8_spec_validates() {
    let errors = spec_validator::validate(&SUBS_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_subs_imm8_runner_256_cases() {
    run_with(&SUBS_IMM8, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SUBS_IMM8 should pass 256 random iterations");
}

#[test]
fn rp2350_cmp_imm8_spec_validates() {
    let errors = spec_validator::validate(&CMP_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_imm8_runner_256_cases() {
    run_with(&CMP_IMM8, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("CMP_IMM8 should pass 256 random iterations");
}

#[test]
fn rp2350_tst_spec_validates() {
    let errors = spec_validator::validate(&TST);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_tst_runner_256_cases() {
    run_with(&TST, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("TST should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 63 — RP2350 ADCS / SBCS / BICS / MVNS / MULS (5 specs)
// ---------------------------------------------------------------------------

#[test]
fn rp2350_adcs_spec_validates() {
    let errors = spec_validator::validate(&ADCS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adcs_runner_256_cases() {
    run_with(&ADCS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADCS should pass 256 random iterations");
}

#[test]
fn rp2350_sbcs_spec_validates() {
    let errors = spec_validator::validate(&SBCS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbcs_runner_256_cases() {
    run_with(&SBCS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SBCS should pass 256 random iterations");
}

#[test]
fn rp2350_bics_spec_validates() {
    let errors = spec_validator::validate(&BICS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bics_runner_256_cases() {
    run_with(&BICS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("BICS should pass 256 random iterations");
}

#[test]
fn rp2350_mvns_spec_validates() {
    let errors = spec_validator::validate(&MVNS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvns_runner_256_cases() {
    run_with(&MVNS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MVNS should pass 256 random iterations");
}

#[test]
fn rp2350_muls_spec_validates() {
    let errors = spec_validator::validate(&MULS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_muls_runner_256_cases() {
    run_with(&MULS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MULS should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 64 — RP2350 extend / byte-reverse family (6 specs)
// ---------------------------------------------------------------------------

#[test]
fn rp2350_sxth_spec_validates() {
    let errors = spec_validator::validate(&SXTH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sxth_runner_256_cases() {
    run_with(&SXTH, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SXTH should pass 256 random iterations");
}

#[test]
fn rp2350_sxtb_spec_validates() {
    let errors = spec_validator::validate(&SXTB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sxtb_runner_256_cases() {
    run_with(&SXTB, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SXTB should pass 256 random iterations");
}

#[test]
fn rp2350_uxth_spec_validates() {
    let errors = spec_validator::validate(&UXTH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_uxth_runner_256_cases() {
    run_with(&UXTH, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("UXTH should pass 256 random iterations");
}

#[test]
fn rp2350_rev_spec_validates() {
    let errors = spec_validator::validate(&REV);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rev_runner_256_cases() {
    run_with(&REV, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("REV should pass 256 random iterations");
}

#[test]
fn rp2350_rev16_spec_validates() {
    let errors = spec_validator::validate(&REV16);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rev16_runner_256_cases() {
    run_with(&REV16, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("REV16 should pass 256 random iterations");
}

#[test]
fn rp2350_revsh_spec_validates() {
    let errors = spec_validator::validate(&REVSH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_revsh_runner_256_cases() {
    run_with(&REVSH, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("REVSH should pass 256 random iterations");
}

#[test]
fn rp2350_nop_spec_validates() {
    let errors = spec_validator::validate(&NOP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_nop_runner_256_cases() {
    run_with(&NOP, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("NOP should pass 256 random iterations");
}

#[test]
fn rp2350_yield_spec_validates() {
    let errors = spec_validator::validate(&YIELD);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_yield_runner_256_cases() {
    run_with(&YIELD, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("YIELD should pass 256 random iterations");
}

#[test]
fn rp2350_wfe_spec_validates() {
    let errors = spec_validator::validate(&WFE);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_wfe_runner_256_cases() {
    run_with(&WFE, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("WFE should pass 256 random iterations");
}

#[test]
fn rp2350_sev_spec_validates() {
    let errors = spec_validator::validate(&SEV);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sev_runner_256_cases() {
    run_with(&SEV, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SEV should pass 256 random iterations");
}

#[test]
fn rp2350_cpsie_spec_validates() {
    let errors = spec_validator::validate(&CPSIE);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cpsie_runner_256_cases() {
    run_with(&CPSIE, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("CPSIE should pass 256 random iterations");
}

#[test]
fn rp2350_cpsid_spec_validates() {
    let errors = spec_validator::validate(&CPSID);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cpsid_runner_256_cases() {
    run_with(&CPSID, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("CPSID should pass 256 random iterations");
}

#[test]
fn rp2350_push_spec_validates() {
    let errors = spec_validator::validate(&PUSH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_push_runner_256_cases() {
    run_with_bus(
        &PUSH,
        PUSH_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("PUSH should pass 256 random iterations");
}

#[test]
fn rp2350_push_lr_spec_validates() {
    let errors = spec_validator::validate(&PUSH_LR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_push_lr_runner_256_cases() {
    run_with_bus(
        &PUSH_LR,
        PUSH_LR_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("PUSH_LR should pass 256 random iterations");
}

#[test]
fn rp2350_pop_spec_validates() {
    let errors = spec_validator::validate(&POP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_pop_runner_256_cases() {
    run_with(&POP, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("POP should pass 256 random iterations");
}

#[test]
fn rp2350_pop_pc_spec_validates() {
    let errors = spec_validator::validate(&POP_PC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_pop_pc_runner_256_cases() {
    run_with(&POP_PC, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("POP_PC should pass 256 random iterations");
}

#[test]
fn rp2350_ldm_spec_validates() {
    let errors = spec_validator::validate(&LDM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldm_runner_256_cases() {
    run_with(&LDM, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDM should pass 256 random iterations");
}

#[test]
fn rp2350_stm_spec_validates() {
    let errors = spec_validator::validate(&STM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_stm_runner_256_cases() {
    run_with_bus(
        &STM,
        STM_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STM should pass 256 random iterations");
}

#[test]
fn rp2350_bx_spec_validates() {
    let errors = spec_validator::validate(&BX);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bx_runner_256_cases() {
    run_with(&BX, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("BX should pass 256 random iterations");
}

#[test]
fn rp2350_blx_spec_validates() {
    let errors = spec_validator::validate(&BLX);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_blx_runner_256_cases() {
    run_with(&BLX, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("BLX should pass 256 random iterations");
}

#[test]
fn rp2350_b_uncond_spec_validates() {
    let errors = spec_validator::validate(&B_UNCOND);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_b_uncond_runner_256_cases() {
    run_with(&B_UNCOND, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("B uncond should pass 256 random iterations");
}

#[test]
fn rp2350_b_cond_spec_validates() {
    let errors = spec_validator::validate(&B_COND);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_b_cond_runner_512_cases() {
    run_with(&B_COND, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("B<cond> should pass 512 random iterations");
}

#[test]
fn rp2350_dsb_spec_validates() {
    let errors = spec_validator::validate(&DSB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_dsb_runner_256_cases() {
    run_with(&DSB, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("DSB should pass 256 random iterations");
}

#[test]
fn rp2350_dmb_spec_validates() {
    let errors = spec_validator::validate(&DMB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_dmb_runner_256_cases() {
    run_with(&DMB, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("DMB should pass 256 random iterations");
}

#[test]
fn rp2350_isb_spec_validates() {
    let errors = spec_validator::validate(&ISB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_isb_runner_256_cases() {
    run_with(&ISB, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ISB should pass 256 random iterations");
}

#[test]
fn rp2350_add_reg_high_spec_validates() {
    let errors = spec_validator::validate(&ADD_REG_HIGH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_reg_high_runner_256_cases() {
    run_with(&ADD_REG_HIGH, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADD_REG_HIGH should pass 256 random iterations");
}

#[test]
fn rp2350_cmp_reg_high_spec_validates() {
    let errors = spec_validator::validate(&CMP_REG_HIGH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_reg_high_runner_256_cases() {
    run_with(&CMP_REG_HIGH, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("CMP_REG_HIGH should pass 256 random iterations");
}

#[test]
fn rp2350_mov_reg_high_spec_validates() {
    let errors = spec_validator::validate(&MOV_REG_HIGH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mov_reg_high_runner_256_cases() {
    run_with(&MOV_REG_HIGH, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MOV_REG_HIGH should pass 256 random iterations");
}

#[test]
fn rp2350_adr_spec_validates() {
    let errors = spec_validator::validate(&ADR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adr_runner_256_cases() {
    run_with(&ADR, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADR should pass 256 random iterations");
}

#[test]
fn rp2350_add_sp_imm8_spec_validates() {
    let errors = spec_validator::validate(&ADD_SP_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_sp_imm8_runner_256_cases() {
    run_with(&ADD_SP_IMM8, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADD_SP_IMM8 should pass 256 random iterations");
}

#[test]
fn rp2350_adjust_sp_add_spec_validates() {
    let errors = spec_validator::validate(&ADJUST_SP_ADD);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adjust_sp_add_runner_256_cases() {
    run_with(&ADJUST_SP_ADD, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADJUST_SP_ADD should pass 256 random iterations");
}

#[test]
fn rp2350_adjust_sp_sub_spec_validates() {
    let errors = spec_validator::validate(&ADJUST_SP_SUB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adjust_sp_sub_runner_256_cases() {
    run_with(&ADJUST_SP_SUB, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADJUST_SP_SUB should pass 256 random iterations");
}

#[test]
fn rp2350_str_sp_imm8_spec_validates() {
    let errors = spec_validator::validate(&STR_SP_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_sp_imm8_runner_256_cases() {
    run_with_bus(
        &STR_SP_IMM8,
        STR_SP_IMM8_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_SP_IMM8 should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_imm5_spec_validates() {
    let errors = spec_validator::validate(&LDR_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_imm5_runner_256_cases() {
    run_with(&LDR_IMM5, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_str_imm5_spec_validates() {
    let errors = spec_validator::validate(&STR_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_imm5_runner_256_cases() {
    run_with_bus(
        &STR_IMM5,
        STR_IMM5_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_literal_spec_validates() {
    let errors = spec_validator::validate(&LDR_LITERAL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_literal_runner_256_cases() {
    run_with(&LDR_LITERAL, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_LITERAL should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_sp_imm8_spec_validates() {
    let errors = spec_validator::validate(&LDR_SP_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_sp_imm8_runner_256_cases() {
    run_with(&LDR_SP_IMM8, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_SP_IMM8 should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_imm5_spec_validates() {
    let errors = spec_validator::validate(&LDRB_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_imm5_runner_256_cases() {
    run_with(&LDRB_IMM5, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRB_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_strb_imm5_spec_validates() {
    let errors = spec_validator::validate(&STRB_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_imm5_runner_256_cases() {
    run_with_bus(
        &STRB_IMM5,
        STRB_IMM5_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_imm5_spec_validates() {
    let errors = spec_validator::validate(&LDRH_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_imm5_runner_256_cases() {
    run_with(&LDRH_IMM5, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRH_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_strh_imm5_spec_validates() {
    let errors = spec_validator::validate(&STRH_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_imm5_runner_256_cases() {
    run_with_bus(
        &STRH_IMM5,
        STRH_IMM5_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_reg_spec_validates() {
    let errors = spec_validator::validate(&LDR_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_reg_runner_256_cases() {
    run_with(&LDR_REG, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_REG should pass 256 random iterations");
}

#[test]
fn rp2350_str_reg_spec_validates() {
    let errors = spec_validator::validate(&STR_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_reg_runner_256_cases() {
    run_with_bus(
        &STR_REG,
        STR_REG_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_REG should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_reg_spec_validates() {
    let errors = spec_validator::validate(&LDRH_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_reg_runner_256_cases() {
    run_with(&LDRH_REG, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRH_REG should pass 256 random iterations");
}

#[test]
fn rp2350_strh_reg_spec_validates() {
    let errors = spec_validator::validate(&STRH_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_reg_runner_256_cases() {
    run_with_bus(
        &STRH_REG,
        STRH_REG_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_REG should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_reg_spec_validates() {
    let errors = spec_validator::validate(&LDRB_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_reg_runner_256_cases() {
    run_with(&LDRB_REG, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRB_REG should pass 256 random iterations");
}

#[test]
fn rp2350_strb_reg_spec_validates() {
    let errors = spec_validator::validate(&STRB_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_reg_runner_256_cases() {
    run_with_bus(
        &STRB_REG,
        STRB_REG_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_REG should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsb_reg_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsb_reg_runner_256_cases() {
    run_with(&LDRSB_REG, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSB_REG should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsh_reg_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsh_reg_runner_256_cases() {
    run_with(&LDRSH_REG, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSH_REG should pass 256 random iterations");
}

#[test]
fn rp2350_lsls_imm5_spec_validates() {
    let errors = spec_validator::validate(&LSLS_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_lsls_imm5_runner_256_cases() {
    run_with(&LSLS_IMM5, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LSLS_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_lsrs_imm5_spec_validates() {
    let errors = spec_validator::validate(&LSRS_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_lsrs_imm5_runner_256_cases() {
    run_with(&LSRS_IMM5, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LSRS_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_asrs_imm5_spec_validates() {
    let errors = spec_validator::validate(&ASRS_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_asrs_imm5_runner_256_cases() {
    run_with(&ASRS_IMM5, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ASRS_IMM5 should pass 256 random iterations");
}

#[test]
fn rp2350_cmn_spec_validates() {
    let errors = spec_validator::validate(&CMN);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmn_runner_256_cases() {
    run_with(&CMN, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("CMN should pass 256 random iterations");
}

#[test]
fn rp2350_rsbs_spec_validates() {
    let errors = spec_validator::validate(&RSBS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsbs_runner_256_cases() {
    run_with(&RSBS, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("RSBS should pass 256 random iterations");
}

#[test]
fn rp2350_cbz_spec_validates() {
    let errors = spec_validator::validate(&CBZ);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cbz_runner_512_cases() {
    run_with(&CBZ, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CBZ should pass 512 random iterations");
}

#[test]
fn rp2350_cbnz_spec_validates() {
    let errors = spec_validator::validate(&CBNZ);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cbnz_runner_512_cases() {
    run_with(&CBNZ, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CBNZ should pass 512 random iterations");
}

#[test]
fn rp2350_wfi_spec_validates() {
    let errors = spec_validator::validate(&WFI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_wfi_runner_256_cases() {
    run_with(&WFI, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("WFI should pass 256 random iterations");
}

#[test]
fn rp2350_addw_spec_validates() {
    let errors = spec_validator::validate(&ADDW);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_addw_runner_256_cases() {
    run_with(&ADDW, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADDW should pass 256 random iterations");
}

#[test]
fn rp2350_subw_spec_validates() {
    let errors = spec_validator::validate(&SUBW);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_subw_runner_256_cases() {
    run_with(&SUBW, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SUBW should pass 256 random iterations");
}

#[test]
fn rp2350_movw_spec_validates() {
    let errors = spec_validator::validate(&MOVW);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_movw_runner_256_cases() {
    run_with(&MOVW, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MOVW should pass 256 random iterations");
}

#[test]
fn rp2350_movt_spec_validates() {
    let errors = spec_validator::validate(&MOVT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_movt_runner_256_cases() {
    run_with(&MOVT, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MOVT should pass 256 random iterations");
}

#[test]
fn rp2350_sdiv_spec_validates() {
    let errors = spec_validator::validate(&SDIV);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sdiv_runner_512_cases() {
    run_with(&SDIV, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SDIV should pass 512 random iterations");
}

#[test]
fn rp2350_udiv_spec_validates() {
    let errors = spec_validator::validate(&UDIV);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_udiv_runner_512_cases() {
    run_with(&UDIV, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("UDIV should pass 512 random iterations");
}

#[test]
fn rp2350_ubfx_spec_validates() {
    let errors = spec_validator::validate(&UBFX);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ubfx_runner_512_cases() {
    run_with(&UBFX, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("UBFX should pass 512 random iterations");
}

#[test]
fn rp2350_sbfx_spec_validates() {
    let errors = spec_validator::validate(&SBFX);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbfx_runner_512_cases() {
    run_with(&SBFX, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBFX should pass 512 random iterations");
}

#[test]
fn rp2350_bfi_spec_validates() {
    let errors = spec_validator::validate(&BFI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bfi_runner_512_cases() {
    run_with(&BFI, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BFI should pass 512 random iterations");
}

#[test]
fn rp2350_bfc_spec_validates() {
    let errors = spec_validator::validate(&BFC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bfc_runner_512_cases() {
    run_with(&BFC, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BFC should pass 512 random iterations");
}

#[test]
fn rp2350_b_w_spec_validates() {
    let errors = spec_validator::validate(&B_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_b_w_runner_256_cases() {
    run_with(&B_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("B.W should pass 256 random iterations");
}

#[test]
fn rp2350_b_cond_w_spec_validates() {
    let errors = spec_validator::validate(&B_COND_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_b_cond_w_runner_512_cases() {
    run_with(&B_COND_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("B<cond>.W should pass 512 random iterations");
}

#[test]
fn rp2350_pld_imm_spec_validates() {
    let errors = spec_validator::validate(&PLD_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_pld_imm_runner_256_cases() {
    run_with(&PLD_IMM, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("PLD_IMM should pass 256 random iterations");
}

#[test]
fn rp2350_mrs_primask_spec_validates() {
    let errors = spec_validator::validate(&MRS_PRIMASK);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mrs_primask_runner_256_cases() {
    run_with(&MRS_PRIMASK, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MRS_PRIMASK should pass 256 random iterations");
}

#[test]
fn rp2350_msr_primask_spec_validates() {
    let errors = spec_validator::validate(&MSR_PRIMASK);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_msr_primask_runner_256_cases() {
    run_with(&MSR_PRIMASK, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MSR_PRIMASK should pass 256 random iterations");
}

#[test]
fn rp2350_mrs_control_spec_validates() {
    let errors = spec_validator::validate(&MRS_CONTROL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mrs_control_runner_256_cases() {
    run_with(&MRS_CONTROL, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MRS_CONTROL should pass 256 random iterations");
}

#[test]
fn rp2350_msr_control_spec_validates() {
    let errors = spec_validator::validate(&MSR_CONTROL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_msr_control_runner_256_cases() {
    run_with(&MSR_CONTROL, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MSR_CONTROL should pass 256 random iterations");
}

#[test]
fn rp2350_mrs_msp_spec_validates() {
    let errors = spec_validator::validate(&MRS_MSP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mrs_msp_runner_256_cases() {
    run_with(&MRS_MSP, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MRS_MSP should pass 256 random iterations");
}

#[test]
fn rp2350_msr_msp_spec_validates() {
    let errors = spec_validator::validate(&MSR_MSP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_msr_msp_runner_256_cases() {
    run_with(&MSR_MSP, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MSR_MSP should pass 256 random iterations");
}

#[test]
fn rp2350_mrs_psp_spec_validates() {
    let errors = spec_validator::validate(&MRS_PSP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mrs_psp_runner_256_cases() {
    run_with(&MRS_PSP, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MRS_PSP should pass 256 random iterations");
}

#[test]
fn rp2350_msr_psp_spec_validates() {
    let errors = spec_validator::validate(&MSR_PSP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_msr_psp_runner_256_cases() {
    run_with(&MSR_PSP, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MSR_PSP should pass 256 random iterations");
}

#[test]
fn rp2350_mrs_apsr_spec_validates() {
    let errors = spec_validator::validate(&MRS_APSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mrs_apsr_runner_256_cases() {
    run_with(&MRS_APSR, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MRS_APSR should pass 256 random iterations");
}

#[test]
fn rp2350_msr_apsr_spec_validates() {
    let errors = spec_validator::validate(&MSR_APSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_msr_apsr_runner_256_cases() {
    run_with(&MSR_APSR, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MSR_APSR should pass 256 random iterations");
}

#[test]
fn rp2350_mov_w_spec_validates() {
    let errors = spec_validator::validate(&MOV_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mov_w_runner_256_cases() {
    run_with(&MOV_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MOV_W should pass 256 random iterations");
}

#[test]
fn rp2350_mvn_w_spec_validates() {
    let errors = spec_validator::validate(&MVN_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvn_w_runner_256_cases() {
    run_with(&MVN_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MVN_W should pass 256 random iterations");
}

#[test]
fn rp2350_and_w_spec_validates() {
    let errors = spec_validator::validate(&AND_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_and_w_runner_256_cases() {
    run_with(&AND_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("AND_W should pass 256 random iterations");
}

#[test]
fn rp2350_orr_w_spec_validates() {
    let errors = spec_validator::validate(&ORR_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orr_w_runner_256_cases() {
    run_with(&ORR_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ORR_W should pass 256 random iterations");
}

#[test]
fn rp2350_eor_w_spec_validates() {
    let errors = spec_validator::validate(&EOR_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eor_w_runner_256_cases() {
    run_with(&EOR_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("EOR_W should pass 256 random iterations");
}

#[test]
fn rp2350_bic_w_spec_validates() {
    let errors = spec_validator::validate(&BIC_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bic_w_runner_256_cases() {
    run_with(&BIC_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("BIC_W should pass 256 random iterations");
}

#[test]
fn rp2350_orn_w_spec_validates() {
    let errors = spec_validator::validate(&ORN_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orn_w_runner_256_cases() {
    run_with(&ORN_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ORN_W should pass 256 random iterations");
}

#[test]
fn rp2350_add_w_spec_validates() {
    let errors = spec_validator::validate(&ADD_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_w_runner_256_cases() {
    run_with(&ADD_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("ADD_W should pass 256 random iterations");
}

#[test]
fn rp2350_sub_w_spec_validates() {
    let errors = spec_validator::validate(&SUB_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sub_w_runner_256_cases() {
    run_with(&SUB_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("SUB_W should pass 256 random iterations");
}

#[test]
fn rp2350_adc_w_spec_validates() {
    let errors = spec_validator::validate(&ADC_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adc_w_runner_512_cases() {
    run_with(&ADC_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADC_W should pass 512 random iterations");
}

#[test]
fn rp2350_sbc_w_spec_validates() {
    let errors = spec_validator::validate(&SBC_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbc_w_runner_512_cases() {
    run_with(&SBC_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBC_W should pass 512 random iterations");
}

#[test]
fn rp2350_rsb_w_spec_validates() {
    let errors = spec_validator::validate(&RSB_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsb_w_runner_256_cases() {
    run_with(&RSB_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("RSB_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_w_spec_validates() {
    let errors = spec_validator::validate(&LDR_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_w_runner_256_cases() {
    run_with(&LDR_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_W should pass 256 random iterations");
}

#[test]
fn rp2350_str_w_spec_validates() {
    let errors = spec_validator::validate(&STR_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_w_runner_256_cases() {
    run_with_bus(
        &STR_W,
        STR_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_w_spec_validates() {
    let errors = spec_validator::validate(&LDRB_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_w_runner_256_cases() {
    run_with(&LDRB_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRB_W should pass 256 random iterations");
}

#[test]
fn rp2350_strb_w_spec_validates() {
    let errors = spec_validator::validate(&STRB_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_w_runner_256_cases() {
    run_with_bus(
        &STRB_W,
        STRB_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_w_spec_validates() {
    let errors = spec_validator::validate(&LDRH_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_w_runner_256_cases() {
    run_with(&LDRH_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRH_W should pass 256 random iterations");
}

#[test]
fn rp2350_strh_w_spec_validates() {
    let errors = spec_validator::validate(&STRH_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_w_runner_256_cases() {
    run_with_bus(
        &STRH_W,
        STRH_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsb_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsb_w_runner_256_cases() {
    run_with(&LDRSB_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSB_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsh_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsh_w_runner_256_cases() {
    run_with(&LDRSH_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSH_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_literal_w_spec_validates() {
    let errors = spec_validator::validate(&LDR_LITERAL_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_literal_w_runner_256_cases() {
    run_with(&LDR_LITERAL_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_LITERAL_W should pass 256 random iterations");
}

#[test]
fn rp2350_mrs_ipsr_spec_validates() {
    let errors = spec_validator::validate(&MRS_IPSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mrs_ipsr_runner_256_cases() {
    run_with(&MRS_IPSR, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MRS_IPSR should pass 256 random iterations");
}

#[test]
fn rp2350_mrs_epsr_spec_validates() {
    let errors = spec_validator::validate(&MRS_EPSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mrs_epsr_runner_256_cases() {
    run_with(&MRS_EPSR, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MRS_EPSR should pass 256 random iterations");
}

#[test]
fn rp2350_mrs_xpsr_spec_validates() {
    let errors = spec_validator::validate(&MRS_XPSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mrs_xpsr_runner_512_cases() {
    run_with(&MRS_XPSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MRS_XPSR should pass 512 random iterations");
}

#[test]
fn rp2350_msr_xpsr_spec_validates() {
    let errors = spec_validator::validate(&MSR_XPSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_msr_xpsr_runner_256_cases() {
    run_with(&MSR_XPSR, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("MSR_XPSR should pass 256 random iterations");
}

#[test]
fn rp2350_ands_w_spec_validates() {
    let errors = spec_validator::validate(&ANDS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ands_w_runner_512_cases() {
    run_with(&ANDS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ANDS_W should pass 512 random iterations");
}

#[test]
fn rp2350_orrs_w_spec_validates() {
    let errors = spec_validator::validate(&ORRS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orrs_w_runner_512_cases() {
    run_with(&ORRS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORRS_W should pass 512 random iterations");
}

#[test]
fn rp2350_eors_w_spec_validates() {
    let errors = spec_validator::validate(&EORS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eors_w_runner_512_cases() {
    run_with(&EORS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EORS_W should pass 512 random iterations");
}

#[test]
fn rp2350_adds_w_spec_validates() {
    let errors = spec_validator::validate(&ADDS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adds_w_runner_512_cases() {
    run_with(&ADDS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADDS_W should pass 512 random iterations");
}

#[test]
fn rp2350_subs_w_spec_validates() {
    let errors = spec_validator::validate(&SUBS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_subs_w_runner_512_cases() {
    run_with(&SUBS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUBS_W should pass 512 random iterations");
}

#[test]
fn rp2350_cmn_w_spec_validates() {
    let errors = spec_validator::validate(&CMN_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmn_w_runner_512_cases() {
    run_with(&CMN_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMN_W should pass 512 random iterations");
}

#[test]
fn rp2350_cmp_w_spec_validates() {
    let errors = spec_validator::validate(&CMP_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_w_runner_512_cases() {
    run_with(&CMP_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMP_W should pass 512 random iterations");
}

#[test]
fn rp2350_tst_w_spec_validates() {
    let errors = spec_validator::validate(&TST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_tst_w_runner_512_cases() {
    run_with(&TST_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TST_W should pass 512 random iterations");
}

#[test]
fn rp2350_teq_w_spec_validates() {
    let errors = spec_validator::validate(&TEQ_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_teq_w_runner_512_cases() {
    run_with(&TEQ_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TEQ_W should pass 512 random iterations");
}

#[test]
fn rp2350_pli_imm_spec_validates() {
    let errors = spec_validator::validate(&PLI_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_pli_imm_runner_256_cases() {
    run_with(&PLI_IMM, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("PLI_IMM should pass 256 random iterations");
}

#[test]
fn rp2350_mov_imm_w_spec_validates() {
    let errors = spec_validator::validate(&MOV_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mov_imm_w_runner_512_cases() {
    run_with(&MOV_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MOV_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_mvn_imm_w_spec_validates() {
    let errors = spec_validator::validate(&MVN_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvn_imm_w_runner_512_cases() {
    run_with(&MVN_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVN_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_and_imm_w_spec_validates() {
    let errors = spec_validator::validate(&AND_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_and_imm_w_runner_512_cases() {
    run_with(&AND_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("AND_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_orr_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ORR_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orr_imm_w_runner_512_cases() {
    run_with(&ORR_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORR_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_eor_imm_w_spec_validates() {
    let errors = spec_validator::validate(&EOR_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eor_imm_w_runner_512_cases() {
    run_with(&EOR_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EOR_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_bic_imm_w_spec_validates() {
    let errors = spec_validator::validate(&BIC_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bic_imm_w_runner_512_cases() {
    run_with(&BIC_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BIC_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_add_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ADD_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_imm_w_runner_512_cases() {
    run_with(&ADD_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADD_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_sub_imm_w_spec_validates() {
    let errors = spec_validator::validate(&SUB_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sub_imm_w_runner_512_cases() {
    run_with(&SUB_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUB_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_adc_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ADC_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adc_imm_w_runner_512_cases() {
    run_with(&ADC_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADC_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_sbc_imm_w_spec_validates() {
    let errors = spec_validator::validate(&SBC_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbc_imm_w_runner_512_cases() {
    run_with(&SBC_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBC_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_rsb_imm_w_spec_validates() {
    let errors = spec_validator::validate(&RSB_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsb_imm_w_runner_512_cases() {
    run_with(&RSB_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSB_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_tst_imm_w_spec_validates() {
    let errors = spec_validator::validate(&TST_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_tst_imm_w_runner_512_cases() {
    run_with(&TST_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TST_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_teq_imm_w_spec_validates() {
    let errors = spec_validator::validate(&TEQ_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_teq_imm_w_runner_512_cases() {
    run_with(&TEQ_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TEQ_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_cmn_imm_w_spec_validates() {
    let errors = spec_validator::validate(&CMN_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmn_imm_w_runner_512_cases() {
    run_with(&CMN_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMN_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_cmp_imm_w_spec_validates() {
    let errors = spec_validator::validate(&CMP_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_imm_w_runner_512_cases() {
    run_with(&CMP_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMP_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_ldr_neg_w_spec_validates() {
    let errors = spec_validator::validate(&LDR_NEG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_neg_w_runner_256_cases() {
    run_with(&LDR_NEG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_NEG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_neg_w_spec_validates() {
    let errors = spec_validator::validate(&LDRB_NEG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_neg_w_runner_256_cases() {
    run_with(&LDRB_NEG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRB_NEG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_neg_w_spec_validates() {
    let errors = spec_validator::validate(&LDRH_NEG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_neg_w_runner_256_cases() {
    run_with(&LDRH_NEG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRH_NEG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsb_neg_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_NEG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsb_neg_w_runner_256_cases() {
    run_with(&LDRSB_NEG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSB_NEG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsh_neg_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_NEG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsh_neg_w_runner_256_cases() {
    run_with(&LDRSH_NEG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSH_NEG_W should pass 256 random iterations");
}

#[test]
fn rp2350_str_neg_w_spec_validates() {
    let errors = spec_validator::validate(&STR_NEG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_neg_w_runner_256_cases() {
    run_with_bus(
        &STR_NEG_W,
        STR_NEG_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_NEG_W should pass 256 random iterations");
}

#[test]
fn rp2350_strb_neg_w_spec_validates() {
    let errors = spec_validator::validate(&STRB_NEG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_neg_w_runner_256_cases() {
    run_with_bus(
        &STRB_NEG_W,
        STRB_NEG_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_NEG_W should pass 256 random iterations");
}

#[test]
fn rp2350_strh_neg_w_spec_validates() {
    let errors = spec_validator::validate(&STRH_NEG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_neg_w_runner_256_cases() {
    run_with_bus(
        &STRH_NEG_W,
        STRH_NEG_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_NEG_W should pass 256 random iterations");
}

#[test]
fn rp2350_mov_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&MOV_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mov_imm_w_rot_runner_512_cases() {
    run_with(&MOV_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MOV_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_mvn_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&MVN_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvn_imm_w_rot_runner_512_cases() {
    run_with(&MVN_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVN_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_and_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&AND_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_and_imm_w_rot_runner_512_cases() {
    run_with(&AND_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("AND_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_orr_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ORR_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orr_imm_w_rot_runner_512_cases() {
    run_with(&ORR_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORR_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_eor_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&EOR_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eor_imm_w_rot_runner_512_cases() {
    run_with(&EOR_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EOR_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_bic_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&BIC_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bic_imm_w_rot_runner_512_cases() {
    run_with(&BIC_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BIC_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_add_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ADD_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_imm_w_rot_runner_512_cases() {
    run_with(&ADD_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADD_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_sub_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&SUB_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sub_imm_w_rot_runner_512_cases() {
    run_with(&SUB_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUB_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_adc_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ADC_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adc_imm_w_rot_runner_512_cases() {
    run_with(&ADC_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADC_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_sbc_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&SBC_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbc_imm_w_rot_runner_512_cases() {
    run_with(&SBC_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBC_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_rsb_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&RSB_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsb_imm_w_rot_runner_512_cases() {
    run_with(&RSB_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSB_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_tst_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&TST_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_tst_imm_w_rot_runner_512_cases() {
    run_with(&TST_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TST_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_teq_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&TEQ_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_teq_imm_w_rot_runner_512_cases() {
    run_with(&TEQ_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TEQ_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_cmn_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&CMN_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmn_imm_w_rot_runner_512_cases() {
    run_with(&CMN_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMN_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_cmp_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&CMP_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_imm_w_rot_runner_512_cases() {
    run_with(&CMP_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMP_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_movs_imm_w_spec_validates() {
    let errors = spec_validator::validate(&MOVS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_movs_imm_w_runner_512_cases() {
    run_with(&MOVS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MOVS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_mvns_imm_w_spec_validates() {
    let errors = spec_validator::validate(&MVNS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvns_imm_w_runner_512_cases() {
    run_with(&MVNS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVNS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_ands_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ANDS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ands_imm_w_runner_512_cases() {
    run_with(&ANDS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ANDS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_orrs_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ORRS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orrs_imm_w_runner_512_cases() {
    run_with(&ORRS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORRS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_eors_imm_w_spec_validates() {
    let errors = spec_validator::validate(&EORS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eors_imm_w_runner_512_cases() {
    run_with(&EORS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EORS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_bics_imm_w_spec_validates() {
    let errors = spec_validator::validate(&BICS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bics_imm_w_runner_512_cases() {
    run_with(&BICS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BICS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_adds_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ADDS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adds_imm_w_runner_512_cases() {
    run_with(&ADDS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADDS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_subs_imm_w_spec_validates() {
    let errors = spec_validator::validate(&SUBS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_subs_imm_w_runner_512_cases() {
    run_with(&SUBS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUBS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_adcs_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ADCS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adcs_imm_w_runner_512_cases() {
    run_with(&ADCS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADCS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_sbcs_imm_w_spec_validates() {
    let errors = spec_validator::validate(&SBCS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbcs_imm_w_runner_512_cases() {
    run_with(&SBCS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBCS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_rsbs_imm_w_spec_validates() {
    let errors = spec_validator::validate(&RSBS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsbs_imm_w_runner_512_cases() {
    run_with(&RSBS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSBS_IMM_W should pass 512 random iterations");
}

#[test]
fn rp2350_movs_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&MOVS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_movs_imm_w_rot_runner_512_cases() {
    run_with(&MOVS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MOVS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_mvns_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&MVNS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvns_imm_w_rot_runner_512_cases() {
    run_with(&MVNS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVNS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_ands_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ANDS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ands_imm_w_rot_runner_512_cases() {
    run_with(&ANDS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ANDS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_orrs_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ORRS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orrs_imm_w_rot_runner_512_cases() {
    run_with(&ORRS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORRS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_eors_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&EORS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eors_imm_w_rot_runner_512_cases() {
    run_with(&EORS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EORS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_bics_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&BICS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bics_imm_w_rot_runner_512_cases() {
    run_with(&BICS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BICS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_adds_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ADDS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adds_imm_w_rot_runner_512_cases() {
    run_with(&ADDS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADDS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_subs_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&SUBS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_subs_imm_w_rot_runner_512_cases() {
    run_with(&SUBS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUBS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_adcs_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ADCS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adcs_imm_w_rot_runner_512_cases() {
    run_with(&ADCS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADCS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_sbcs_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&SBCS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbcs_imm_w_rot_runner_512_cases() {
    run_with(&SBCS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBCS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_rsbs_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&RSBS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsbs_imm_w_rot_runner_512_cases() {
    run_with(&RSBS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSBS_IMM_W_ROT should pass 512 random iterations");
}

#[test]
fn rp2350_bics_w_spec_validates() {
    let errors = spec_validator::validate(&BICS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bics_w_runner_512_cases() {
    run_with(&BICS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BICS_W should pass 512 random iterations");
}

#[test]
fn rp2350_adcs_w_spec_validates() {
    let errors = spec_validator::validate(&ADCS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adcs_w_runner_512_cases() {
    run_with(&ADCS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADCS_W should pass 512 random iterations");
}

#[test]
fn rp2350_sbcs_w_spec_validates() {
    let errors = spec_validator::validate(&SBCS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbcs_w_runner_512_cases() {
    run_with(&SBCS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBCS_W should pass 512 random iterations");
}

#[test]
fn rp2350_rsbs_w_spec_validates() {
    let errors = spec_validator::validate(&RSBS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsbs_w_runner_512_cases() {
    run_with(&RSBS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSBS_W should pass 512 random iterations");
}

#[test]
fn rp2350_movs_w_spec_validates() {
    let errors = spec_validator::validate(&MOVS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_movs_w_runner_512_cases() {
    run_with(&MOVS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MOVS_W should pass 512 random iterations");
}

#[test]
fn rp2350_mvns_w_spec_validates() {
    let errors = spec_validator::validate(&MVNS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvns_w_runner_512_cases() {
    run_with(&MVNS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVNS_W should pass 512 random iterations");
}

#[test]
fn rp2350_orns_w_spec_validates() {
    let errors = spec_validator::validate(&ORNS_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orns_w_runner_512_cases() {
    run_with(&ORNS_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORNS_W should pass 512 random iterations");
}

#[test]
fn rp2350_ldr_reg_w_spec_validates() {
    let errors = spec_validator::validate(&LDR_REG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_reg_w_runner_256_cases() {
    run_with(&LDR_REG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_REG_W should pass 256 random iterations");
}

#[test]
fn rp2350_str_reg_w_spec_validates() {
    let errors = spec_validator::validate(&STR_REG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_reg_w_runner_256_cases() {
    run_with_bus(
        &STR_REG_W,
        STR_REG_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_REG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_reg_w_spec_validates() {
    let errors = spec_validator::validate(&LDRB_REG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_reg_w_runner_256_cases() {
    run_with(&LDRB_REG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRB_REG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_reg_w_spec_validates() {
    let errors = spec_validator::validate(&LDRH_REG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_reg_w_runner_256_cases() {
    run_with(&LDRH_REG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRH_REG_W should pass 256 random iterations");
}

#[test]
fn rp2350_strb_reg_w_spec_validates() {
    let errors = spec_validator::validate(&STRB_REG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_reg_w_runner_256_cases() {
    run_with_bus(
        &STRB_REG_W,
        STRB_REG_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_REG_W should pass 256 random iterations");
}

#[test]
fn rp2350_strh_reg_w_spec_validates() {
    let errors = spec_validator::validate(&STRH_REG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_reg_w_runner_256_cases() {
    run_with_bus(
        &STRH_REG_W,
        STRH_REG_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_REG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsb_reg_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_REG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsb_reg_w_runner_256_cases() {
    run_with(&LDRSB_REG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSB_REG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsh_reg_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_REG_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsh_reg_w_runner_256_cases() {
    run_with(&LDRSH_REG_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSH_REG_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDR_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_pre_w_runner_256_cases() {
    run_with(&LDR_PRE_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDR_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_post_w_runner_256_cases() {
    run_with(&LDR_POST_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_str_pre_w_spec_validates() {
    let errors = spec_validator::validate(&STR_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_pre_w_runner_256_cases() {
    run_with_bus(
        &STR_PRE_W,
        STR_PRE_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_str_post_w_spec_validates() {
    let errors = spec_validator::validate(&STR_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_post_w_runner_256_cases() {
    run_with_bus(
        &STR_POST_W,
        STR_POST_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDRB_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_pre_w_runner_256_cases() {
    run_with(&LDRB_PRE_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRB_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDRB_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_post_w_runner_256_cases() {
    run_with(&LDRB_POST_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRB_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDRH_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_pre_w_runner_256_cases() {
    run_with(&LDRH_PRE_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRH_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDRH_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_post_w_runner_256_cases() {
    run_with(&LDRH_POST_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRH_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_strb_pre_w_spec_validates() {
    let errors = spec_validator::validate(&STRB_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_pre_w_runner_256_cases() {
    run_with_bus(
        &STRB_PRE_W,
        STRB_PRE_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_strb_post_w_spec_validates() {
    let errors = spec_validator::validate(&STRB_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_post_w_runner_256_cases() {
    run_with_bus(
        &STRB_POST_W,
        STRB_POST_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_strh_pre_w_spec_validates() {
    let errors = spec_validator::validate(&STRH_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_pre_w_runner_256_cases() {
    run_with_bus(
        &STRH_PRE_W,
        STRH_PRE_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_strh_post_w_spec_validates() {
    let errors = spec_validator::validate(&STRH_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_post_w_runner_256_cases() {
    run_with_bus(
        &STRH_POST_W,
        STRH_POST_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsb_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsb_pre_w_runner_256_cases() {
    run_with(&LDRSB_PRE_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSB_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsb_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsb_post_w_runner_256_cases() {
    run_with(&LDRSB_POST_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSB_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsh_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsh_pre_w_runner_256_cases() {
    run_with(&LDRSH_PRE_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSH_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsh_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsh_post_w_runner_256_cases() {
    run_with(&LDRSH_POST_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRSH_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_neg_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDR_NEG_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_neg_pre_w_runner_256_cases() {
    run_with(&LDR_NEG_PRE_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_NEG_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldr_neg_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDR_NEG_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldr_neg_post_w_runner_256_cases() {
    run_with(&LDR_NEG_POST_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDR_NEG_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_str_neg_pre_w_spec_validates() {
    let errors = spec_validator::validate(&STR_NEG_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_neg_pre_w_runner_256_cases() {
    run_with_bus(
        &STR_NEG_PRE_W,
        STR_NEG_PRE_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_NEG_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_str_neg_post_w_spec_validates() {
    let errors = spec_validator::validate(&STR_NEG_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_str_neg_post_w_runner_256_cases() {
    run_with_bus(
        &STR_NEG_POST_W,
        STR_NEG_POST_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STR_NEG_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_neg_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDRB_NEG_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_neg_pre_w_runner_256_cases() {
    run_with(&LDRB_NEG_PRE_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRB_NEG_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrb_neg_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDRB_NEG_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrb_neg_post_w_runner_256_cases() {
    run_with(
        &LDRB_NEG_POST_W,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("LDRB_NEG_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_neg_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDRH_NEG_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_neg_pre_w_runner_256_cases() {
    run_with(&LDRH_NEG_PRE_W, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("LDRH_NEG_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrh_neg_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDRH_NEG_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrh_neg_post_w_runner_256_cases() {
    run_with(
        &LDRH_NEG_POST_W,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("LDRH_NEG_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_strb_neg_pre_w_spec_validates() {
    let errors = spec_validator::validate(&STRB_NEG_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_neg_pre_w_runner_256_cases() {
    run_with_bus(
        &STRB_NEG_PRE_W,
        STRB_NEG_PRE_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_NEG_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_strb_neg_post_w_spec_validates() {
    let errors = spec_validator::validate(&STRB_NEG_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strb_neg_post_w_runner_256_cases() {
    run_with_bus(
        &STRB_NEG_POST_W,
        STRB_NEG_POST_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRB_NEG_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_strh_neg_pre_w_spec_validates() {
    let errors = spec_validator::validate(&STRH_NEG_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_neg_pre_w_runner_256_cases() {
    run_with_bus(
        &STRH_NEG_PRE_W,
        STRH_NEG_PRE_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_NEG_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_strh_neg_post_w_spec_validates() {
    let errors = spec_validator::validate(&STRH_NEG_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_strh_neg_post_w_runner_256_cases() {
    run_with_bus(
        &STRH_NEG_POST_W,
        STRH_NEG_POST_W_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("STRH_NEG_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsb_neg_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_NEG_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsb_neg_pre_w_runner_256_cases() {
    run_with(
        &LDRSB_NEG_PRE_W,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("LDRSB_NEG_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsb_neg_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_NEG_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsb_neg_post_w_runner_256_cases() {
    run_with(
        &LDRSB_NEG_POST_W,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("LDRSB_NEG_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsh_neg_pre_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_NEG_PRE_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsh_neg_pre_w_runner_256_cases() {
    run_with(
        &LDRSH_NEG_PRE_W,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("LDRSH_NEG_PRE_W should pass 256 random iterations");
}

#[test]
fn rp2350_ldrsh_neg_post_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_NEG_POST_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ldrsh_neg_post_w_runner_256_cases() {
    run_with(
        &LDRSH_NEG_POST_W,
        RunConfig { cases: 256 },
        init_rp2350_state,
    )
    .expect("LDRSH_NEG_POST_W should pass 256 random iterations");
}

#[test]
fn rp2350_lsl_w_imm_spec_validates() {
    let errors = spec_validator::validate(&LSL_W_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_lsl_w_imm_runner_512_cases() {
    run_with(&LSL_W_IMM, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LSL_W_IMM should pass 512 random iterations");
}

#[test]
fn rp2350_lsr_w_imm_spec_validates() {
    let errors = spec_validator::validate(&LSR_W_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_lsr_w_imm_runner_512_cases() {
    run_with(&LSR_W_IMM, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LSR_W_IMM should pass 512 random iterations");
}

#[test]
fn rp2350_asr_w_imm_spec_validates() {
    let errors = spec_validator::validate(&ASR_W_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_asr_w_imm_runner_512_cases() {
    run_with(&ASR_W_IMM, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ASR_W_IMM should pass 512 random iterations");
}

#[test]
fn rp2350_ror_w_imm_spec_validates() {
    let errors = spec_validator::validate(&ROR_W_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ror_w_imm_runner_512_cases() {
    run_with(&ROR_W_IMM, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ROR_W_IMM should pass 512 random iterations");
}

#[test]
fn rp2350_lsls_w_imm_spec_validates() {
    let errors = spec_validator::validate(&LSLS_W_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_lsls_w_imm_runner_512_cases() {
    run_with(&LSLS_W_IMM, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LSLS_W_IMM should pass 512 random iterations");
}

#[test]
fn rp2350_lsrs_w_imm_spec_validates() {
    let errors = spec_validator::validate(&LSRS_W_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_lsrs_w_imm_runner_512_cases() {
    run_with(&LSRS_W_IMM, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LSRS_W_IMM should pass 512 random iterations");
}

#[test]
fn rp2350_asrs_w_imm_spec_validates() {
    let errors = spec_validator::validate(&ASRS_W_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_asrs_w_imm_runner_512_cases() {
    run_with(&ASRS_W_IMM, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ASRS_W_IMM should pass 512 random iterations");
}

#[test]
fn rp2350_rors_w_imm_spec_validates() {
    let errors = spec_validator::validate(&RORS_W_IMM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rors_w_imm_runner_512_cases() {
    run_with(&RORS_W_IMM, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RORS_W_IMM should pass 512 random iterations");
}

#[test]
fn rp2350_add_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ADD_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_w_lsl_runner_512_cases() {
    run_with(&ADD_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADD_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_sub_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&SUB_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sub_w_lsl_runner_512_cases() {
    run_with(&SUB_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUB_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_and_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&AND_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_and_w_lsl_runner_512_cases() {
    run_with(&AND_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("AND_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_orr_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ORR_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orr_w_lsl_runner_512_cases() {
    run_with(&ORR_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORR_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_eor_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&EOR_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eor_w_lsl_runner_512_cases() {
    run_with(&EOR_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EOR_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_bic_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&BIC_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bic_w_lsl_runner_512_cases() {
    run_with(&BIC_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BIC_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_adc_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ADC_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adc_w_lsl_runner_512_cases() {
    run_with(&ADC_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADC_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_sbc_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&SBC_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbc_w_lsl_runner_512_cases() {
    run_with(&SBC_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBC_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_rsb_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&RSB_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsb_w_lsl_runner_512_cases() {
    run_with(&RSB_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSB_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_mvn_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&MVN_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvn_w_lsl_runner_512_cases() {
    run_with(&MVN_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVN_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_orn_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ORN_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orn_w_lsl_runner_512_cases() {
    run_with(&ORN_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORN_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_cmp_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&CMP_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_w_lsl_runner_512_cases() {
    run_with(&CMP_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMP_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_cmn_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&CMN_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmn_w_lsl_runner_512_cases() {
    run_with(&CMN_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMN_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_tst_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&TST_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_tst_w_lsl_runner_512_cases() {
    run_with(&TST_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TST_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_teq_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&TEQ_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_teq_w_lsl_runner_512_cases() {
    run_with(&TEQ_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TEQ_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_adds_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ADDS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adds_w_lsl_runner_512_cases() {
    run_with(&ADDS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADDS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_subs_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&SUBS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_subs_w_lsl_runner_512_cases() {
    run_with(&SUBS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUBS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_ands_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ANDS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_ands_w_lsl_runner_512_cases() {
    run_with(&ANDS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ANDS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_orrs_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ORRS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orrs_w_lsl_runner_512_cases() {
    run_with(&ORRS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORRS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_eors_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&EORS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eors_w_lsl_runner_512_cases() {
    run_with(&EORS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EORS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_bics_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&BICS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bics_w_lsl_runner_512_cases() {
    run_with(&BICS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BICS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_adcs_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ADCS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adcs_w_lsl_runner_512_cases() {
    run_with(&ADCS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADCS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_sbcs_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&SBCS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbcs_w_lsl_runner_512_cases() {
    run_with(&SBCS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBCS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_rsbs_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&RSBS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsbs_w_lsl_runner_512_cases() {
    run_with(&RSBS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSBS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_mvns_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&MVNS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvns_w_lsl_runner_512_cases() {
    run_with(&MVNS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVNS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_orns_w_lsl_spec_validates() {
    let errors = spec_validator::validate(&ORNS_W_LSL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orns_w_lsl_runner_512_cases() {
    run_with(&ORNS_W_LSL, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORNS_W_LSL should pass 512 random iterations");
}

#[test]
fn rp2350_add_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ADD_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_w_lsr_runner_512_cases() {
    run_with(&ADD_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADD_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_add_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ADD_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_w_asr_runner_512_cases() {
    run_with(&ADD_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADD_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_add_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ADD_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_add_w_ror_runner_512_cases() {
    run_with(&ADD_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADD_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_sub_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&SUB_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sub_w_lsr_runner_512_cases() {
    run_with(&SUB_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUB_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_sub_w_asr_spec_validates() {
    let errors = spec_validator::validate(&SUB_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sub_w_asr_runner_512_cases() {
    run_with(&SUB_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUB_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_sub_w_ror_spec_validates() {
    let errors = spec_validator::validate(&SUB_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sub_w_ror_runner_512_cases() {
    run_with(&SUB_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SUB_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_and_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&AND_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_and_w_lsr_runner_512_cases() {
    run_with(&AND_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("AND_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_and_w_asr_spec_validates() {
    let errors = spec_validator::validate(&AND_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_and_w_asr_runner_512_cases() {
    run_with(&AND_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("AND_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_and_w_ror_spec_validates() {
    let errors = spec_validator::validate(&AND_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_and_w_ror_runner_512_cases() {
    run_with(&AND_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("AND_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_orr_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ORR_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orr_w_lsr_runner_512_cases() {
    run_with(&ORR_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORR_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_orr_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ORR_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orr_w_asr_runner_512_cases() {
    run_with(&ORR_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORR_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_orr_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ORR_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orr_w_ror_runner_512_cases() {
    run_with(&ORR_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORR_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_eor_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&EOR_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eor_w_lsr_runner_512_cases() {
    run_with(&EOR_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EOR_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_eor_w_asr_spec_validates() {
    let errors = spec_validator::validate(&EOR_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eor_w_asr_runner_512_cases() {
    run_with(&EOR_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EOR_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_eor_w_ror_spec_validates() {
    let errors = spec_validator::validate(&EOR_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_eor_w_ror_runner_512_cases() {
    run_with(&EOR_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("EOR_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_bic_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&BIC_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bic_w_lsr_runner_512_cases() {
    run_with(&BIC_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BIC_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_bic_w_asr_spec_validates() {
    let errors = spec_validator::validate(&BIC_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bic_w_asr_runner_512_cases() {
    run_with(&BIC_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BIC_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_bic_w_ror_spec_validates() {
    let errors = spec_validator::validate(&BIC_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_bic_w_ror_runner_512_cases() {
    run_with(&BIC_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("BIC_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_adc_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ADC_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adc_w_lsr_runner_512_cases() {
    run_with(&ADC_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADC_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_adc_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ADC_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adc_w_asr_runner_512_cases() {
    run_with(&ADC_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADC_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_adc_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ADC_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_adc_w_ror_runner_512_cases() {
    run_with(&ADC_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ADC_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_sbc_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&SBC_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbc_w_lsr_runner_512_cases() {
    run_with(&SBC_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBC_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_sbc_w_asr_spec_validates() {
    let errors = spec_validator::validate(&SBC_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbc_w_asr_runner_512_cases() {
    run_with(&SBC_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBC_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_sbc_w_ror_spec_validates() {
    let errors = spec_validator::validate(&SBC_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_sbc_w_ror_runner_512_cases() {
    run_with(&SBC_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("SBC_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_rsb_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&RSB_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsb_w_lsr_runner_512_cases() {
    run_with(&RSB_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSB_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_rsb_w_asr_spec_validates() {
    let errors = spec_validator::validate(&RSB_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsb_w_asr_runner_512_cases() {
    run_with(&RSB_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSB_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_rsb_w_ror_spec_validates() {
    let errors = spec_validator::validate(&RSB_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_rsb_w_ror_runner_512_cases() {
    run_with(&RSB_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("RSB_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_mvn_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&MVN_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvn_w_lsr_runner_512_cases() {
    run_with(&MVN_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVN_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_mvn_w_asr_spec_validates() {
    let errors = spec_validator::validate(&MVN_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvn_w_asr_runner_512_cases() {
    run_with(&MVN_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVN_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_mvn_w_ror_spec_validates() {
    let errors = spec_validator::validate(&MVN_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_mvn_w_ror_runner_512_cases() {
    run_with(&MVN_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("MVN_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_orn_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ORN_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orn_w_lsr_runner_512_cases() {
    run_with(&ORN_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORN_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_orn_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ORN_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orn_w_asr_runner_512_cases() {
    run_with(&ORN_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORN_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_orn_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ORN_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_orn_w_ror_runner_512_cases() {
    run_with(&ORN_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORN_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_cmp_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&CMP_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_w_lsr_runner_512_cases() {
    run_with(&CMP_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMP_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_cmp_w_asr_spec_validates() {
    let errors = spec_validator::validate(&CMP_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_w_asr_runner_512_cases() {
    run_with(&CMP_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMP_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_cmp_w_ror_spec_validates() {
    let errors = spec_validator::validate(&CMP_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmp_w_ror_runner_512_cases() {
    run_with(&CMP_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMP_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_cmn_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&CMN_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmn_w_lsr_runner_512_cases() {
    run_with(&CMN_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMN_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_cmn_w_asr_spec_validates() {
    let errors = spec_validator::validate(&CMN_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmn_w_asr_runner_512_cases() {
    run_with(&CMN_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMN_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_cmn_w_ror_spec_validates() {
    let errors = spec_validator::validate(&CMN_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_cmn_w_ror_runner_512_cases() {
    run_with(&CMN_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("CMN_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_tst_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&TST_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_tst_w_lsr_runner_512_cases() {
    run_with(&TST_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TST_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_tst_w_asr_spec_validates() {
    let errors = spec_validator::validate(&TST_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_tst_w_asr_runner_512_cases() {
    run_with(&TST_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TST_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_tst_w_ror_spec_validates() {
    let errors = spec_validator::validate(&TST_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_tst_w_ror_runner_512_cases() {
    run_with(&TST_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TST_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_teq_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&TEQ_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_teq_w_lsr_runner_512_cases() {
    run_with(&TEQ_W_LSR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TEQ_W_LSR should pass 512 random iterations");
}

#[test]
fn rp2350_teq_w_asr_spec_validates() {
    let errors = spec_validator::validate(&TEQ_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_teq_w_asr_runner_512_cases() {
    run_with(&TEQ_W_ASR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TEQ_W_ASR should pass 512 random iterations");
}

#[test]
fn rp2350_teq_w_ror_spec_validates() {
    let errors = spec_validator::validate(&TEQ_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rp2350_teq_w_ror_runner_512_cases() {
    run_with(&TEQ_W_ROR, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("TEQ_W_ROR should pass 512 random iterations");
}

#[test]
fn rp2350_adds_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ADDS_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_adds_w_lsr_runner_512_cases() {
    run_with(&ADDS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("ADDS_W_LSR");
}
#[test]
fn rp2350_adds_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ADDS_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_adds_w_asr_runner_512_cases() {
    run_with(&ADDS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("ADDS_W_ASR");
}
#[test]
fn rp2350_adds_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ADDS_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_adds_w_ror_runner_512_cases() {
    run_with(&ADDS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("ADDS_W_ROR");
}
#[test]
fn rp2350_subs_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&SUBS_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_subs_w_lsr_runner_512_cases() {
    run_with(&SUBS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("SUBS_W_LSR");
}
#[test]
fn rp2350_subs_w_asr_spec_validates() {
    let errors = spec_validator::validate(&SUBS_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_subs_w_asr_runner_512_cases() {
    run_with(&SUBS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("SUBS_W_ASR");
}
#[test]
fn rp2350_subs_w_ror_spec_validates() {
    let errors = spec_validator::validate(&SUBS_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_subs_w_ror_runner_512_cases() {
    run_with(&SUBS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("SUBS_W_ROR");
}
#[test]
fn rp2350_adcs_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ADCS_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_adcs_w_lsr_runner_512_cases() {
    run_with(&ADCS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("ADCS_W_LSR");
}
#[test]
fn rp2350_adcs_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ADCS_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_adcs_w_asr_runner_512_cases() {
    run_with(&ADCS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("ADCS_W_ASR");
}
#[test]
fn rp2350_adcs_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ADCS_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_adcs_w_ror_runner_512_cases() {
    run_with(&ADCS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("ADCS_W_ROR");
}
#[test]
fn rp2350_sbcs_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&SBCS_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_sbcs_w_lsr_runner_512_cases() {
    run_with(&SBCS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("SBCS_W_LSR");
}
#[test]
fn rp2350_sbcs_w_asr_spec_validates() {
    let errors = spec_validator::validate(&SBCS_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_sbcs_w_asr_runner_512_cases() {
    run_with(&SBCS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("SBCS_W_ASR");
}
#[test]
fn rp2350_sbcs_w_ror_spec_validates() {
    let errors = spec_validator::validate(&SBCS_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_sbcs_w_ror_runner_512_cases() {
    run_with(&SBCS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("SBCS_W_ROR");
}
#[test]
fn rp2350_rsbs_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&RSBS_W_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_rsbs_w_lsr_runner_512_cases() {
    run_with(&RSBS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("RSBS_W_LSR");
}
#[test]
fn rp2350_rsbs_w_asr_spec_validates() {
    let errors = spec_validator::validate(&RSBS_W_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_rsbs_w_asr_runner_512_cases() {
    run_with(&RSBS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("RSBS_W_ASR");
}
#[test]
fn rp2350_rsbs_w_ror_spec_validates() {
    let errors = spec_validator::validate(&RSBS_W_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_rsbs_w_ror_runner_512_cases() {
    run_with(&RSBS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("RSBS_W_ROR");
}

#[test]
fn rp2350_ands_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ANDS_W_LSR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_ands_w_lsr_runner_512_cases() {
    run_with(&ANDS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("ANDS_W_LSR");
}
#[test]
fn rp2350_ands_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ANDS_W_ASR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_ands_w_asr_runner_512_cases() {
    run_with(&ANDS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("ANDS_W_ASR");
}
#[test]
fn rp2350_ands_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ANDS_W_ROR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_ands_w_ror_runner_512_cases() {
    run_with(&ANDS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("ANDS_W_ROR");
}
#[test]
fn rp2350_orrs_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ORRS_W_LSR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_orrs_w_lsr_runner_512_cases() {
    run_with(&ORRS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("ORRS_W_LSR");
}
#[test]
fn rp2350_orrs_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ORRS_W_ASR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_orrs_w_asr_runner_512_cases() {
    run_with(&ORRS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("ORRS_W_ASR");
}
#[test]
fn rp2350_orrs_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ORRS_W_ROR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_orrs_w_ror_runner_512_cases() {
    run_with(&ORRS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("ORRS_W_ROR");
}
#[test]
fn rp2350_eors_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&EORS_W_LSR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_eors_w_lsr_runner_512_cases() {
    run_with(&EORS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("EORS_W_LSR");
}
#[test]
fn rp2350_eors_w_asr_spec_validates() {
    let errors = spec_validator::validate(&EORS_W_ASR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_eors_w_asr_runner_512_cases() {
    run_with(&EORS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("EORS_W_ASR");
}
#[test]
fn rp2350_eors_w_ror_spec_validates() {
    let errors = spec_validator::validate(&EORS_W_ROR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_eors_w_ror_runner_512_cases() {
    run_with(&EORS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("EORS_W_ROR");
}
#[test]
fn rp2350_bics_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&BICS_W_LSR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_bics_w_lsr_runner_512_cases() {
    run_with(&BICS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("BICS_W_LSR");
}
#[test]
fn rp2350_bics_w_asr_spec_validates() {
    let errors = spec_validator::validate(&BICS_W_ASR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_bics_w_asr_runner_512_cases() {
    run_with(&BICS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("BICS_W_ASR");
}
#[test]
fn rp2350_bics_w_ror_spec_validates() {
    let errors = spec_validator::validate(&BICS_W_ROR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_bics_w_ror_runner_512_cases() {
    run_with(&BICS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("BICS_W_ROR");
}
#[test]
fn rp2350_mvns_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&MVNS_W_LSR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_mvns_w_lsr_runner_512_cases() {
    run_with(&MVNS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("MVNS_W_LSR");
}
#[test]
fn rp2350_mvns_w_asr_spec_validates() {
    let errors = spec_validator::validate(&MVNS_W_ASR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_mvns_w_asr_runner_512_cases() {
    run_with(&MVNS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("MVNS_W_ASR");
}
#[test]
fn rp2350_mvns_w_ror_spec_validates() {
    let errors = spec_validator::validate(&MVNS_W_ROR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_mvns_w_ror_runner_512_cases() {
    run_with(&MVNS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("MVNS_W_ROR");
}
#[test]
fn rp2350_orns_w_lsr_spec_validates() {
    let errors = spec_validator::validate(&ORNS_W_LSR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_orns_w_lsr_runner_512_cases() {
    run_with(&ORNS_W_LSR, RunConfig { cases: 512 }, init_rp2350_state).expect("ORNS_W_LSR");
}
#[test]
fn rp2350_orns_w_asr_spec_validates() {
    let errors = spec_validator::validate(&ORNS_W_ASR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_orns_w_asr_runner_512_cases() {
    run_with(&ORNS_W_ASR, RunConfig { cases: 512 }, init_rp2350_state).expect("ORNS_W_ASR");
}
#[test]
fn rp2350_orns_w_ror_spec_validates() {
    let errors = spec_validator::validate(&ORNS_W_ROR);
    assert!(errors.is_empty(), "{:?}", errors);
}
#[test]
fn rp2350_orns_w_ror_runner_512_cases() {
    run_with(&ORNS_W_ROR, RunConfig { cases: 512 }, init_rp2350_state).expect("ORNS_W_ROR");
}

// ORN.W / ORNS.W #imm12 (modified-immediate, byte-rep + rotation, S=0/S=1).
#[test]
fn rp2350_orn_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ORN_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_orn_imm_w_runner_512_cases() {
    run_with(&ORN_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORN_IMM_W should pass 512 random iterations");
}
#[test]
fn rp2350_orns_imm_w_spec_validates() {
    let errors = spec_validator::validate(&ORNS_IMM_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_orns_imm_w_runner_512_cases() {
    run_with(&ORNS_IMM_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORNS_IMM_W should pass 512 random iterations");
}
#[test]
fn rp2350_orn_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ORN_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_orn_imm_w_rot_runner_512_cases() {
    run_with(&ORN_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORN_IMM_W_ROT should pass 512 random iterations");
}
#[test]
fn rp2350_orns_imm_w_rot_spec_validates() {
    let errors = spec_validator::validate(&ORNS_IMM_W_ROT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_orns_imm_w_rot_runner_512_cases() {
    run_with(&ORNS_IMM_W_ROT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("ORNS_IMM_W_ROT should pass 512 random iterations");
}

// LDRB_LITERAL_W / LDRH_LITERAL_W / LDRSB_LITERAL_W / LDRSH_LITERAL_W
// PC-relative literal byte/halfword/signed loads (Thumb-32, U=1 positive offset).
#[test]
fn rp2350_ldrb_literal_w_spec_validates() {
    let errors = spec_validator::validate(&LDRB_LITERAL_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrb_literal_w_runner_512_cases() {
    run_with(&LDRB_LITERAL_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LDRB_LITERAL_W should pass 512 random iterations");
}
#[test]
fn rp2350_ldrh_literal_w_spec_validates() {
    let errors = spec_validator::validate(&LDRH_LITERAL_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrh_literal_w_runner_512_cases() {
    run_with(&LDRH_LITERAL_W, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LDRH_LITERAL_W should pass 512 random iterations");
}
#[test]
fn rp2350_ldrsb_literal_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_LITERAL_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrsb_literal_w_runner_512_cases() {
    run_with(
        &LDRSB_LITERAL_W,
        RunConfig { cases: 512 },
        init_rp2350_state,
    )
    .expect("LDRSB_LITERAL_W should pass 512 random iterations");
}
#[test]
fn rp2350_ldrsh_literal_w_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_LITERAL_W);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrsh_literal_w_runner_512_cases() {
    run_with(
        &LDRSH_LITERAL_W,
        RunConfig { cases: 512 },
        init_rp2350_state,
    )
    .expect("LDRSH_LITERAL_W should pass 512 random iterations");
}

// LDRT/STRT family — T4 P=1,U=1,W=0 unprivileged load/store (positive
// imm8 offset, no writeback; executes as the plain offset form under the
// privileged-only model).
#[test]
fn rp2350_ldrt_spec_validates() {
    let errors = spec_validator::validate(&LDRT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrt_runner_512_cases() {
    run_with(&LDRT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LDRT should pass 512 random iterations");
}
#[test]
fn rp2350_ldrbt_spec_validates() {
    let errors = spec_validator::validate(&LDRBT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrbt_runner_512_cases() {
    run_with(&LDRBT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LDRBT should pass 512 random iterations");
}
#[test]
fn rp2350_ldrht_spec_validates() {
    let errors = spec_validator::validate(&LDRHT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrht_runner_512_cases() {
    run_with(&LDRHT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LDRHT should pass 512 random iterations");
}
#[test]
fn rp2350_ldrsbt_spec_validates() {
    let errors = spec_validator::validate(&LDRSBT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrsbt_runner_512_cases() {
    run_with(&LDRSBT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LDRSBT should pass 512 random iterations");
}
#[test]
fn rp2350_ldrsht_spec_validates() {
    let errors = spec_validator::validate(&LDRSHT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_ldrsht_runner_512_cases() {
    run_with(&LDRSHT, RunConfig { cases: 512 }, init_rp2350_state)
        .expect("LDRSHT should pass 512 random iterations");
}
#[test]
fn rp2350_strt_spec_validates() {
    let errors = spec_validator::validate(&STRT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_strt_runner_512_cases() {
    run_with_bus(
        &STRT,
        STRT_BUS_PROPERTIES,
        RunConfig { cases: 512 },
        init_rp2350_state,
    )
    .expect("STRT should pass 512 random iterations");
}
#[test]
fn rp2350_strbt_spec_validates() {
    let errors = spec_validator::validate(&STRBT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_strbt_runner_512_cases() {
    run_with_bus(
        &STRBT,
        STRBT_BUS_PROPERTIES,
        RunConfig { cases: 512 },
        init_rp2350_state,
    )
    .expect("STRBT should pass 512 random iterations");
}
#[test]
fn rp2350_strht_spec_validates() {
    let errors = spec_validator::validate(&STRHT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}
#[test]
fn rp2350_strht_runner_512_cases() {
    run_with_bus(
        &STRHT,
        STRHT_BUS_PROPERTIES,
        RunConfig { cases: 512 },
        init_rp2350_state,
    )
    .expect("STRHT should pass 512 random iterations");
}
