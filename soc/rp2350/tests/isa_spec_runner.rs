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
use essiun_rp2350::isa_spec::*;
use essiun_testkit::properties::{RUNNER_RAM_BASE, RunConfig, run_with, run_with_bus};

/// Fresh CPU state with PC pointing into the runner's RAM window, SP at
/// the top of the window, and `it_state = 0` (Cortex-M33 IT block
/// inactive — see DESIGN.md §13.7 Exclusion K).
fn init_rp2350_state() -> CpuState {
    let mut s = CpuState::default();
    s.reg.set_pc(RUNNER_RAM_BASE);
    s.reg.set_sp_main(RUNNER_RAM_BASE + 0x4000);
    // `it_state` defaults to 0 via `CpuState::default()`, but set it
    // explicitly to make the "Layer 1 runs outside any IT block"
    // contract from DESIGN.md §13.7 visible at the call site.
    s.reg.it_state = 0;
    s
}

/// Generate the per-spec test pair: `<name>::validates` (Layer-1 spec
/// validation) and `<name>::runner` (proptest runner, N random cases).
///
/// One macro line per spec replaces the old ~12-line hand-written pair —
/// adding a new spec's tests is now a single line (S-D2). Store specs
/// pass their `*_BUS_PROPERTIES` via `bus:` to route through
/// `run_with_bus`.
macro_rules! spec_runner_tests {
    ($($name:ident: $spec:ident $(, bus: $bus:ident)?, cases: $cases:literal;)+) => {
        $(
            mod $name {
                use super::*;

                #[test]
                fn validates() {
                    let errors = spec_validator::validate(&$spec);
                    assert!(
                        errors.is_empty(),
                        concat!(stringify!($spec), " spec validation: {:?}"),
                        errors
                    );
                }

                #[test]
                fn runner() {
                    spec_runner_tests!(@run $spec $(, $bus)?, $cases);
                }
            }
        )+
    };
    (@run $spec:ident, $bus:ident, $cases:literal) => {
        run_with_bus(&$spec, $bus, RunConfig { cases: $cases }, init_rp2350_state).expect(concat!(
            stringify!($spec),
            " should pass ",
            stringify!($cases),
            " random iterations"
        ));
    };
    (@run $spec:ident, $cases:literal) => {
        run_with(&$spec, RunConfig { cases: $cases }, init_rp2350_state).expect(concat!(
            stringify!($spec),
            " should pass ",
            stringify!($cases),
            " random iterations"
        ));
    };
}

spec_runner_tests! {
    uxtb: UXTB, cases: 256;
    bl: BL, cases: 256;
    adds_reg3: ADDS_REG3, cases: 256;
    subs_reg3: SUBS_REG3, cases: 256;
    ands: ANDS, cases: 256;
    eors: EORS, cases: 256;
    orrs: ORRS, cases: 256;
    lsls: LSLS, cases: 256;
    lsrs: LSRS, cases: 256;
    asrs: ASRS, cases: 256;
    rors: RORS, cases: 256;
    cmp_reg: CMP_REG, cases: 256;
    movs_imm8: MOVS_IMM8, cases: 256;
    adds_imm3: ADDS_IMM3, cases: 256;
    subs_imm3: SUBS_IMM3, cases: 256;
    adds_imm8: ADDS_IMM8, cases: 256;
    subs_imm8: SUBS_IMM8, cases: 256;
    cmp_imm8: CMP_IMM8, cases: 256;
    tst: TST, cases: 256;
    adcs: ADCS, cases: 256;
    sbcs: SBCS, cases: 256;
    bics: BICS, cases: 256;
    mvns: MVNS, cases: 256;
    muls: MULS, cases: 256;
    sxth: SXTH, cases: 256;
    sxtb: SXTB, cases: 256;
    uxth: UXTH, cases: 256;
    rev: REV, cases: 256;
    rev16: REV16, cases: 256;
    revsh: REVSH, cases: 256;
    nop: NOP, cases: 256;
    r#yield: YIELD, cases: 256;
    wfe: WFE, cases: 256;
    sev: SEV, cases: 256;
    cpsie: CPSIE, cases: 256;
    cpsid: CPSID, cases: 256;
    push: PUSH, bus: PUSH_BUS_PROPERTIES, cases: 256;
    push_lr: PUSH_LR, bus: PUSH_LR_BUS_PROPERTIES, cases: 256;
    pop: POP, cases: 256;
    pop_pc: POP_PC, cases: 256;
    ldm: LDM, cases: 256;
    stm: STM, bus: STM_BUS_PROPERTIES, cases: 256;
    bx: BX, cases: 256;
    blx: BLX, cases: 256;
    b_uncond: B_UNCOND, cases: 256;
    b_cond: B_COND, cases: 512;
    dsb: DSB, cases: 256;
    dmb: DMB, cases: 256;
    isb: ISB, cases: 256;
    add_reg_high: ADD_REG_HIGH, cases: 256;
    cmp_reg_high: CMP_REG_HIGH, cases: 256;
    mov_reg_high: MOV_REG_HIGH, cases: 256;
    adr: ADR, cases: 256;
    add_sp_imm8: ADD_SP_IMM8, cases: 256;
    adjust_sp_add: ADJUST_SP_ADD, cases: 256;
    adjust_sp_sub: ADJUST_SP_SUB, cases: 256;
    str_sp_imm8: STR_SP_IMM8, bus: STR_SP_IMM8_BUS_PROPERTIES, cases: 256;
    ldr_imm5: LDR_IMM5, cases: 256;
    str_imm5: STR_IMM5, bus: STR_IMM5_BUS_PROPERTIES, cases: 256;
    ldr_literal: LDR_LITERAL, cases: 256;
    ldr_sp_imm8: LDR_SP_IMM8, cases: 256;
    ldrb_imm5: LDRB_IMM5, cases: 256;
    strb_imm5: STRB_IMM5, bus: STRB_IMM5_BUS_PROPERTIES, cases: 256;
    ldrh_imm5: LDRH_IMM5, cases: 256;
    strh_imm5: STRH_IMM5, bus: STRH_IMM5_BUS_PROPERTIES, cases: 256;
    ldr_reg: LDR_REG, cases: 256;
    str_reg: STR_REG, bus: STR_REG_BUS_PROPERTIES, cases: 256;
    ldrh_reg: LDRH_REG, cases: 256;
    strh_reg: STRH_REG, bus: STRH_REG_BUS_PROPERTIES, cases: 256;
    ldrb_reg: LDRB_REG, cases: 256;
    strb_reg: STRB_REG, bus: STRB_REG_BUS_PROPERTIES, cases: 256;
    ldrsb_reg: LDRSB_REG, cases: 256;
    ldrsh_reg: LDRSH_REG, cases: 256;
    lsls_imm5: LSLS_IMM5, cases: 256;
    lsrs_imm5: LSRS_IMM5, cases: 256;
    asrs_imm5: ASRS_IMM5, cases: 256;
    cmn: CMN, cases: 256;
    rsbs: RSBS, cases: 256;
    cbz: CBZ, cases: 512;
    cbnz: CBNZ, cases: 512;
    wfi: WFI, cases: 256;
    addw: ADDW, cases: 256;
    subw: SUBW, cases: 256;
    movw: MOVW, cases: 256;
    movt: MOVT, cases: 256;
    sdiv: SDIV, cases: 512;
    udiv: UDIV, cases: 512;
    ubfx: UBFX, cases: 512;
    sbfx: SBFX, cases: 512;
    bfi: BFI, cases: 512;
    bfc: BFC, cases: 512;
    b_w: B_W, cases: 256;
    b_cond_w: B_COND_W, cases: 512;
    pld_imm: PLD_IMM, cases: 256;
    mrs_primask: MRS_PRIMASK, cases: 256;
    msr_primask: MSR_PRIMASK, cases: 256;
    mrs_control: MRS_CONTROL, cases: 256;
    msr_control: MSR_CONTROL, cases: 256;
    mrs_msp: MRS_MSP, cases: 256;
    msr_msp: MSR_MSP, cases: 256;
    mrs_psp: MRS_PSP, cases: 256;
    msr_psp: MSR_PSP, cases: 256;
    mrs_apsr: MRS_APSR, cases: 256;
    msr_apsr: MSR_APSR, cases: 256;
    mrs_basepri: MRS_BASEPRI, cases: 256;
    mrs_basepri_max: MRS_BASEPRI_MAX, cases: 256;
    msr_basepri: MSR_BASEPRI, cases: 256;
    msr_basepri_max: MSR_BASEPRI_MAX, cases: 512;
    mrs_faultmask: MRS_FAULTMASK, cases: 256;
    msr_faultmask: MSR_FAULTMASK, cases: 256;
    mov_w: MOV_W, cases: 256;
    mvn_w: MVN_W, cases: 256;
    and_w: AND_W, cases: 256;
    orr_w: ORR_W, cases: 256;
    eor_w: EOR_W, cases: 256;
    bic_w: BIC_W, cases: 256;
    orn_w: ORN_W, cases: 256;
    add_w: ADD_W, cases: 256;
    sub_w: SUB_W, cases: 256;
    adc_w: ADC_W, cases: 512;
    sbc_w: SBC_W, cases: 512;
    rsb_w: RSB_W, cases: 256;
    ldr_w: LDR_W, cases: 256;
    str_w: STR_W, bus: STR_W_BUS_PROPERTIES, cases: 256;
    ldrb_w: LDRB_W, cases: 256;
    strb_w: STRB_W, bus: STRB_W_BUS_PROPERTIES, cases: 256;
    ldrh_w: LDRH_W, cases: 256;
    strh_w: STRH_W, bus: STRH_W_BUS_PROPERTIES, cases: 256;
    ldrsb_w: LDRSB_W, cases: 256;
    ldrsh_w: LDRSH_W, cases: 256;
    ldr_literal_w: LDR_LITERAL_W, cases: 256;
    mrs_ipsr: MRS_IPSR, cases: 256;
    mrs_epsr: MRS_EPSR, cases: 256;
    mrs_xpsr: MRS_XPSR, cases: 512;
    msr_xpsr: MSR_XPSR, cases: 256;
    ands_w: ANDS_W, cases: 512;
    orrs_w: ORRS_W, cases: 512;
    eors_w: EORS_W, cases: 512;
    adds_w: ADDS_W, cases: 512;
    subs_w: SUBS_W, cases: 512;
    cmn_w: CMN_W, cases: 512;
    cmp_w: CMP_W, cases: 512;
    tst_w: TST_W, cases: 512;
    teq_w: TEQ_W, cases: 512;
    pli_imm: PLI_IMM, cases: 256;
    pld_lit: PLD_LIT, cases: 256;
    pli_lit: PLI_LIT, cases: 256;
    pld_neg: PLD_NEG, cases: 256;
    pli_neg: PLI_NEG, cases: 256;
    pld_reg: PLD_REG, cases: 256;
    pli_reg: PLI_REG, cases: 256;
    preload_reserved: PRELOAD_RESERVED, cases: 256;
    mov_imm_w: MOV_IMM_W, cases: 512;
    mvn_imm_w: MVN_IMM_W, cases: 512;
    and_imm_w: AND_IMM_W, cases: 512;
    orr_imm_w: ORR_IMM_W, cases: 512;
    eor_imm_w: EOR_IMM_W, cases: 512;
    bic_imm_w: BIC_IMM_W, cases: 512;
    add_imm_w: ADD_IMM_W, cases: 512;
    sub_imm_w: SUB_IMM_W, cases: 512;
    adc_imm_w: ADC_IMM_W, cases: 512;
    sbc_imm_w: SBC_IMM_W, cases: 512;
    rsb_imm_w: RSB_IMM_W, cases: 512;
    tst_imm_w: TST_IMM_W, cases: 512;
    teq_imm_w: TEQ_IMM_W, cases: 512;
    cmn_imm_w: CMN_IMM_W, cases: 512;
    cmp_imm_w: CMP_IMM_W, cases: 512;
    ldr_neg_w: LDR_NEG_W, cases: 256;
    ldrb_neg_w: LDRB_NEG_W, cases: 256;
    ldrh_neg_w: LDRH_NEG_W, cases: 256;
    ldrsb_neg_w: LDRSB_NEG_W, cases: 256;
    ldrsh_neg_w: LDRSH_NEG_W, cases: 256;
    str_neg_w: STR_NEG_W, bus: STR_NEG_W_BUS_PROPERTIES, cases: 256;
    strb_neg_w: STRB_NEG_W, bus: STRB_NEG_W_BUS_PROPERTIES, cases: 256;
    strh_neg_w: STRH_NEG_W, bus: STRH_NEG_W_BUS_PROPERTIES, cases: 256;
    mov_imm_w_rot: MOV_IMM_W_ROT, cases: 512;
    mvn_imm_w_rot: MVN_IMM_W_ROT, cases: 512;
    and_imm_w_rot: AND_IMM_W_ROT, cases: 512;
    orr_imm_w_rot: ORR_IMM_W_ROT, cases: 512;
    eor_imm_w_rot: EOR_IMM_W_ROT, cases: 512;
    bic_imm_w_rot: BIC_IMM_W_ROT, cases: 512;
    add_imm_w_rot: ADD_IMM_W_ROT, cases: 512;
    sub_imm_w_rot: SUB_IMM_W_ROT, cases: 512;
    adc_imm_w_rot: ADC_IMM_W_ROT, cases: 512;
    sbc_imm_w_rot: SBC_IMM_W_ROT, cases: 512;
    rsb_imm_w_rot: RSB_IMM_W_ROT, cases: 512;
    tst_imm_w_rot: TST_IMM_W_ROT, cases: 512;
    teq_imm_w_rot: TEQ_IMM_W_ROT, cases: 512;
    cmn_imm_w_rot: CMN_IMM_W_ROT, cases: 512;
    cmp_imm_w_rot: CMP_IMM_W_ROT, cases: 512;
    movs_imm_w: MOVS_IMM_W, cases: 512;
    mvns_imm_w: MVNS_IMM_W, cases: 512;
    ands_imm_w: ANDS_IMM_W, cases: 512;
    orrs_imm_w: ORRS_IMM_W, cases: 512;
    eors_imm_w: EORS_IMM_W, cases: 512;
    bics_imm_w: BICS_IMM_W, cases: 512;
    adds_imm_w: ADDS_IMM_W, cases: 512;
    subs_imm_w: SUBS_IMM_W, cases: 512;
    adcs_imm_w: ADCS_IMM_W, cases: 512;
    sbcs_imm_w: SBCS_IMM_W, cases: 512;
    rsbs_imm_w: RSBS_IMM_W, cases: 512;
    movs_imm_w_rot: MOVS_IMM_W_ROT, cases: 512;
    mvns_imm_w_rot: MVNS_IMM_W_ROT, cases: 512;
    ands_imm_w_rot: ANDS_IMM_W_ROT, cases: 512;
    orrs_imm_w_rot: ORRS_IMM_W_ROT, cases: 512;
    eors_imm_w_rot: EORS_IMM_W_ROT, cases: 512;
    bics_imm_w_rot: BICS_IMM_W_ROT, cases: 512;
    adds_imm_w_rot: ADDS_IMM_W_ROT, cases: 512;
    subs_imm_w_rot: SUBS_IMM_W_ROT, cases: 512;
    adcs_imm_w_rot: ADCS_IMM_W_ROT, cases: 512;
    sbcs_imm_w_rot: SBCS_IMM_W_ROT, cases: 512;
    rsbs_imm_w_rot: RSBS_IMM_W_ROT, cases: 512;
    bics_w: BICS_W, cases: 512;
    adcs_w: ADCS_W, cases: 512;
    sbcs_w: SBCS_W, cases: 512;
    rsbs_w: RSBS_W, cases: 512;
    movs_w: MOVS_W, cases: 512;
    mvns_w: MVNS_W, cases: 512;
    orns_w: ORNS_W, cases: 512;
    ldr_reg_w: LDR_REG_W, cases: 256;
    str_reg_w: STR_REG_W, bus: STR_REG_W_BUS_PROPERTIES, cases: 256;
    ldrb_reg_w: LDRB_REG_W, cases: 256;
    ldrh_reg_w: LDRH_REG_W, cases: 256;
    strb_reg_w: STRB_REG_W, bus: STRB_REG_W_BUS_PROPERTIES, cases: 256;
    strh_reg_w: STRH_REG_W, bus: STRH_REG_W_BUS_PROPERTIES, cases: 256;
    ldrsb_reg_w: LDRSB_REG_W, cases: 256;
    ldrsh_reg_w: LDRSH_REG_W, cases: 256;
    ldr_pre_w: LDR_PRE_W, cases: 256;
    ldr_post_w: LDR_POST_W, cases: 256;
    str_pre_w: STR_PRE_W, bus: STR_PRE_W_BUS_PROPERTIES, cases: 256;
    str_post_w: STR_POST_W, bus: STR_POST_W_BUS_PROPERTIES, cases: 256;
    ldrb_pre_w: LDRB_PRE_W, cases: 256;
    ldrb_post_w: LDRB_POST_W, cases: 256;
    ldrh_pre_w: LDRH_PRE_W, cases: 256;
    ldrh_post_w: LDRH_POST_W, cases: 256;
    strb_pre_w: STRB_PRE_W, bus: STRB_PRE_W_BUS_PROPERTIES, cases: 256;
    strb_post_w: STRB_POST_W, bus: STRB_POST_W_BUS_PROPERTIES, cases: 256;
    strh_pre_w: STRH_PRE_W, bus: STRH_PRE_W_BUS_PROPERTIES, cases: 256;
    strh_post_w: STRH_POST_W, bus: STRH_POST_W_BUS_PROPERTIES, cases: 256;
    ldrsb_pre_w: LDRSB_PRE_W, cases: 256;
    ldrsb_post_w: LDRSB_POST_W, cases: 256;
    ldrsh_pre_w: LDRSH_PRE_W, cases: 256;
    ldrsh_post_w: LDRSH_POST_W, cases: 256;
    ldr_neg_pre_w: LDR_NEG_PRE_W, cases: 256;
    ldr_neg_post_w: LDR_NEG_POST_W, cases: 256;
    str_neg_pre_w: STR_NEG_PRE_W, bus: STR_NEG_PRE_W_BUS_PROPERTIES, cases: 256;
    str_neg_post_w: STR_NEG_POST_W, bus: STR_NEG_POST_W_BUS_PROPERTIES, cases: 256;
    ldrb_neg_pre_w: LDRB_NEG_PRE_W, cases: 256;
    ldrb_neg_post_w: LDRB_NEG_POST_W, cases: 256;
    ldrh_neg_pre_w: LDRH_NEG_PRE_W, cases: 256;
    ldrh_neg_post_w: LDRH_NEG_POST_W, cases: 256;
    strb_neg_pre_w: STRB_NEG_PRE_W, bus: STRB_NEG_PRE_W_BUS_PROPERTIES, cases: 256;
    strb_neg_post_w: STRB_NEG_POST_W, bus: STRB_NEG_POST_W_BUS_PROPERTIES, cases: 256;
    strh_neg_pre_w: STRH_NEG_PRE_W, bus: STRH_NEG_PRE_W_BUS_PROPERTIES, cases: 256;
    strh_neg_post_w: STRH_NEG_POST_W, bus: STRH_NEG_POST_W_BUS_PROPERTIES, cases: 256;
    ldrsb_neg_pre_w: LDRSB_NEG_PRE_W, cases: 256;
    ldrsb_neg_post_w: LDRSB_NEG_POST_W, cases: 256;
    ldrsh_neg_pre_w: LDRSH_NEG_PRE_W, cases: 256;
    ldrsh_neg_post_w: LDRSH_NEG_POST_W, cases: 256;
    lsl_w_imm: LSL_W_IMM, cases: 512;
    lsr_w_imm: LSR_W_IMM, cases: 512;
    asr_w_imm: ASR_W_IMM, cases: 512;
    ror_w_imm: ROR_W_IMM, cases: 512;
    lsls_w_imm: LSLS_W_IMM, cases: 512;
    lsrs_w_imm: LSRS_W_IMM, cases: 512;
    asrs_w_imm: ASRS_W_IMM, cases: 512;
    rors_w_imm: RORS_W_IMM, cases: 512;
    add_w_lsl: ADD_W_LSL, cases: 512;
    sub_w_lsl: SUB_W_LSL, cases: 512;
    and_w_lsl: AND_W_LSL, cases: 512;
    orr_w_lsl: ORR_W_LSL, cases: 512;
    eor_w_lsl: EOR_W_LSL, cases: 512;
    bic_w_lsl: BIC_W_LSL, cases: 512;
    adc_w_lsl: ADC_W_LSL, cases: 512;
    sbc_w_lsl: SBC_W_LSL, cases: 512;
    rsb_w_lsl: RSB_W_LSL, cases: 512;
    mvn_w_lsl: MVN_W_LSL, cases: 512;
    orn_w_lsl: ORN_W_LSL, cases: 512;
    cmp_w_lsl: CMP_W_LSL, cases: 512;
    cmn_w_lsl: CMN_W_LSL, cases: 512;
    tst_w_lsl: TST_W_LSL, cases: 512;
    teq_w_lsl: TEQ_W_LSL, cases: 512;
    adds_w_lsl: ADDS_W_LSL, cases: 512;
    subs_w_lsl: SUBS_W_LSL, cases: 512;
    ands_w_lsl: ANDS_W_LSL, cases: 512;
    orrs_w_lsl: ORRS_W_LSL, cases: 512;
    eors_w_lsl: EORS_W_LSL, cases: 512;
    bics_w_lsl: BICS_W_LSL, cases: 512;
    adcs_w_lsl: ADCS_W_LSL, cases: 512;
    sbcs_w_lsl: SBCS_W_LSL, cases: 512;
    rsbs_w_lsl: RSBS_W_LSL, cases: 512;
    mvns_w_lsl: MVNS_W_LSL, cases: 512;
    orns_w_lsl: ORNS_W_LSL, cases: 512;
    add_w_lsr: ADD_W_LSR, cases: 512;
    add_w_asr: ADD_W_ASR, cases: 512;
    add_w_ror: ADD_W_ROR, cases: 512;
    sub_w_lsr: SUB_W_LSR, cases: 512;
    sub_w_asr: SUB_W_ASR, cases: 512;
    sub_w_ror: SUB_W_ROR, cases: 512;
    and_w_lsr: AND_W_LSR, cases: 512;
    and_w_asr: AND_W_ASR, cases: 512;
    and_w_ror: AND_W_ROR, cases: 512;
    orr_w_lsr: ORR_W_LSR, cases: 512;
    orr_w_asr: ORR_W_ASR, cases: 512;
    orr_w_ror: ORR_W_ROR, cases: 512;
    eor_w_lsr: EOR_W_LSR, cases: 512;
    eor_w_asr: EOR_W_ASR, cases: 512;
    eor_w_ror: EOR_W_ROR, cases: 512;
    bic_w_lsr: BIC_W_LSR, cases: 512;
    bic_w_asr: BIC_W_ASR, cases: 512;
    bic_w_ror: BIC_W_ROR, cases: 512;
    adc_w_lsr: ADC_W_LSR, cases: 512;
    adc_w_asr: ADC_W_ASR, cases: 512;
    adc_w_ror: ADC_W_ROR, cases: 512;
    sbc_w_lsr: SBC_W_LSR, cases: 512;
    sbc_w_asr: SBC_W_ASR, cases: 512;
    sbc_w_ror: SBC_W_ROR, cases: 512;
    rsb_w_lsr: RSB_W_LSR, cases: 512;
    rsb_w_asr: RSB_W_ASR, cases: 512;
    rsb_w_ror: RSB_W_ROR, cases: 512;
    mvn_w_lsr: MVN_W_LSR, cases: 512;
    mvn_w_asr: MVN_W_ASR, cases: 512;
    mvn_w_ror: MVN_W_ROR, cases: 512;
    orn_w_lsr: ORN_W_LSR, cases: 512;
    orn_w_asr: ORN_W_ASR, cases: 512;
    orn_w_ror: ORN_W_ROR, cases: 512;
    cmp_w_lsr: CMP_W_LSR, cases: 512;
    cmp_w_asr: CMP_W_ASR, cases: 512;
    cmp_w_ror: CMP_W_ROR, cases: 512;
    cmn_w_lsr: CMN_W_LSR, cases: 512;
    cmn_w_asr: CMN_W_ASR, cases: 512;
    cmn_w_ror: CMN_W_ROR, cases: 512;
    tst_w_lsr: TST_W_LSR, cases: 512;
    tst_w_asr: TST_W_ASR, cases: 512;
    tst_w_ror: TST_W_ROR, cases: 512;
    teq_w_lsr: TEQ_W_LSR, cases: 512;
    teq_w_asr: TEQ_W_ASR, cases: 512;
    teq_w_ror: TEQ_W_ROR, cases: 512;
    adds_w_lsr: ADDS_W_LSR, cases: 512;
    adds_w_asr: ADDS_W_ASR, cases: 512;
    adds_w_ror: ADDS_W_ROR, cases: 512;
    subs_w_lsr: SUBS_W_LSR, cases: 512;
    subs_w_asr: SUBS_W_ASR, cases: 512;
    subs_w_ror: SUBS_W_ROR, cases: 512;
    adcs_w_lsr: ADCS_W_LSR, cases: 512;
    adcs_w_asr: ADCS_W_ASR, cases: 512;
    adcs_w_ror: ADCS_W_ROR, cases: 512;
    sbcs_w_lsr: SBCS_W_LSR, cases: 512;
    sbcs_w_asr: SBCS_W_ASR, cases: 512;
    sbcs_w_ror: SBCS_W_ROR, cases: 512;
    rsbs_w_lsr: RSBS_W_LSR, cases: 512;
    rsbs_w_asr: RSBS_W_ASR, cases: 512;
    rsbs_w_ror: RSBS_W_ROR, cases: 512;
    ands_w_lsr: ANDS_W_LSR, cases: 512;
    ands_w_asr: ANDS_W_ASR, cases: 512;
    ands_w_ror: ANDS_W_ROR, cases: 512;
    orrs_w_lsr: ORRS_W_LSR, cases: 512;
    orrs_w_asr: ORRS_W_ASR, cases: 512;
    orrs_w_ror: ORRS_W_ROR, cases: 512;
    eors_w_lsr: EORS_W_LSR, cases: 512;
    eors_w_asr: EORS_W_ASR, cases: 512;
    eors_w_ror: EORS_W_ROR, cases: 512;
    bics_w_lsr: BICS_W_LSR, cases: 512;
    bics_w_asr: BICS_W_ASR, cases: 512;
    bics_w_ror: BICS_W_ROR, cases: 512;
    mvns_w_lsr: MVNS_W_LSR, cases: 512;
    mvns_w_asr: MVNS_W_ASR, cases: 512;
    mvns_w_ror: MVNS_W_ROR, cases: 512;
    orns_w_lsr: ORNS_W_LSR, cases: 512;
    orns_w_asr: ORNS_W_ASR, cases: 512;
    orns_w_ror: ORNS_W_ROR, cases: 512;
    orn_imm_w: ORN_IMM_W, cases: 512;
    orns_imm_w: ORNS_IMM_W, cases: 512;
    orn_imm_w_rot: ORN_IMM_W_ROT, cases: 512;
    orns_imm_w_rot: ORNS_IMM_W_ROT, cases: 512;
    ldrb_literal_w: LDRB_LITERAL_W, cases: 512;
    add_w_lsr32: ADD_W_LSR32, cases: 512;
    add_w_asr32: ADD_W_ASR32, cases: 512;
    sub_w_lsr32: SUB_W_LSR32, cases: 512;
    sub_w_asr32: SUB_W_ASR32, cases: 512;
    and_w_lsr32: AND_W_LSR32, cases: 512;
    and_w_asr32: AND_W_ASR32, cases: 512;
    orr_w_lsr32: ORR_W_LSR32, cases: 512;
    orr_w_asr32: ORR_W_ASR32, cases: 512;
    eor_w_lsr32: EOR_W_LSR32, cases: 512;
    eor_w_asr32: EOR_W_ASR32, cases: 512;
    bic_w_lsr32: BIC_W_LSR32, cases: 512;
    bic_w_asr32: BIC_W_ASR32, cases: 512;
    orn_w_lsr32: ORN_W_LSR32, cases: 512;
    orn_w_asr32: ORN_W_ASR32, cases: 512;
    adc_w_lsr32: ADC_W_LSR32, cases: 512;
    adc_w_asr32: ADC_W_ASR32, cases: 512;
    sbc_w_lsr32: SBC_W_LSR32, cases: 512;
    sbc_w_asr32: SBC_W_ASR32, cases: 512;
    rsb_w_lsr32: RSB_W_LSR32, cases: 512;
    rsb_w_asr32: RSB_W_ASR32, cases: 512;
    mvn_w_lsr32: MVN_W_LSR32, cases: 512;
    mvn_w_asr32: MVN_W_ASR32, cases: 512;
    ldr_literal_neg_w: LDR_LITERAL_NEG_W, cases: 512;
    ldrb_literal_neg_w: LDRB_LITERAL_NEG_W, cases: 512;
    ldrh_literal_neg_w: LDRH_LITERAL_NEG_W, cases: 512;
    ldrsb_literal_neg_w: LDRSB_LITERAL_NEG_W, cases: 512;
    ldrsh_literal_neg_w: LDRSH_LITERAL_NEG_W, cases: 512;
    ldrh_literal_w: LDRH_LITERAL_W, cases: 512;
    ldrsb_literal_w: LDRSB_LITERAL_W, cases: 512;
    ldrsh_literal_w: LDRSH_LITERAL_W, cases: 512;
    ldrt: LDRT, cases: 512;
    ldrbt: LDRBT, cases: 512;
    ldrht: LDRHT, cases: 512;
    ldrsbt: LDRSBT, cases: 512;
    ldrsht: LDRSHT, cases: 512;
    strt: STRT, bus: STRT_BUS_PROPERTIES, cases: 512;
    strbt: STRBT, bus: STRBT_BUS_PROPERTIES, cases: 512;
    strht: STRHT, bus: STRHT_BUS_PROPERTIES, cases: 512;
}
