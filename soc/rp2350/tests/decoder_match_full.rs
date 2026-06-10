//! Two CI gates over the full RP2350 spec set:
//!
//! 1. `full_match_set_is_unambiguous` — `validate_match_set` reports
//!    zero matcher-visible ambiguity. The set partitions cleanly
//!    without explicit `match_guard`s thanks to disjoint-domain
//!    reasoning (operand range + operand-vs-baked-value).
//!
//! 2. `match_word_agrees_with_decoder_on_thumb16` — for every 16-bit
//!    word that is not a Thumb-32 prefix, the spec-derived matcher
//!    and the hand-written decoder either both accept or both reject;
//!    the explained (decoder-only) gap is snapshotted by `InsnKind`.

use essiun_core::isa_spec::matcher::{
    CoverageGapReason, MatchEntry, match_entry, match_entry_annotated, match_entry_with_guard,
    match_word, matches_any_prepared, prepare_matcher, validate_match_set,
    verify_match_entry_annotations,
};
use essiun_rp2350::cpu::decode::{DecodedInsn, InsnKind, decode, is_32bit_prefix};
use essiun_rp2350::cpu::state::CpuState;
use essiun_rp2350::isa_spec::*;

/// Every named `InstructionSpec<CpuState>` exported by
/// `essiun_rp2350::isa_spec`. Generated mechanically; keep alphabetised
/// by the order produced by the source file (so additions land at the
/// natural place in the spec module).
const ALL_RP2350_SPECS: &[MatchEntry<CpuState>] = &[
    // Basic Thumb-16 specs (already defined in `isa_spec.rs`, just
    // missing from this list — closes ~34k decoder-only snapshot
    // words covering the M0+ inheritance baseline).
    match_entry(&LSLS_IMM5),
    match_entry(&LSRS_IMM5),
    match_entry(&ASRS_IMM5),
    match_entry(&LSLS),
    match_entry(&LSRS),
    match_entry(&ASRS),
    match_entry(&RORS),
    // NOP_RESERVED claims 0xBF50/60/.../0xBFF0 (11 reserved hint
    // encodings the decoder fires as Nop). Guard restricts to
    // `(hint & 0xF) == 0 && hint >= 0x50` so it doesn't claim NOP /
    // YIELD / WFE / WFI / SEV (lower-nibble 0, hint < 0x50) or the
    // IT block (lower-nibble != 0, 240 encodings).
    match_entry_with_guard(&NOP_RESERVED, |ops: &[u64]| {
        let hint = ops[essiun_rp2350::isa_spec::NOP_RESERVED_OP_HINT];
        (hint & 0xF) == 0 && hint >= 0x50
    }),
    match_entry(&ADDS_REG3),
    match_entry(&SUBS_REG3),
    match_entry(&ADDS_IMM3),
    match_entry(&SUBS_IMM3),
    match_entry(&MOVS_IMM8),
    match_entry(&CMP_IMM8),
    match_entry(&ADDS_IMM8),
    match_entry(&SUBS_IMM8),
    match_entry(&REV16),
    match_entry(&LDR_IMM5),
    match_entry(&STR_IMM5),
    match_entry(&LDRB_IMM5),
    match_entry(&STRB_IMM5),
    match_entry(&LDRH_IMM5),
    match_entry(&STRH_IMM5),
    match_entry(&LDR_SP_IMM8),
    match_entry(&STR_SP_IMM8),
    match_entry(&ADD_SP_IMM8),
    match_entry(&UXTB),
    match_entry(&BL),
    match_entry(&ANDS),
    match_entry(&EORS),
    match_entry(&ORRS),
    match_entry(&CMP_REG),
    match_entry(&TST),
    match_entry(&ADCS),
    match_entry(&SBCS),
    match_entry(&BICS),
    match_entry(&MVNS),
    match_entry(&MULS),
    match_entry(&SXTH),
    match_entry(&SXTB),
    match_entry(&UXTH),
    match_entry(&REV),
    match_entry(&REVSH),
    match_entry(&NOP),
    match_entry(&YIELD),
    match_entry(&WFI),
    match_entry(&WFE),
    match_entry(&SEV),
    match_entry(&CPSIE),
    match_entry(&CPSID),
    match_entry(&PUSH),
    match_entry(&PUSH_LR),
    match_entry(&POP),
    match_entry(&POP_PC),
    match_entry(&LDM),
    match_entry(&STM),
    // Branches — BX/BLX restrict Rm to low registers and seed Rm
    // pre-state to a Thumb-aligned target inside SRAM (mirrors rp2040).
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
    match_entry(&B_UNCOND),
    match_entry(&B_COND),
    match_entry(&DSB),
    match_entry(&DMB),
    match_entry(&ISB),
    // High-register variants — Rd/Rm restricted to low registers
    // (max=12) at the spec level; decoder accepts SP/LR/PC.
    // Shared `HIGH_REG_OPERANDS` const labels both operands "Rd"/"Rm"
    // (CMP reuses the ADD/MOV layout).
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
    match_entry(&ADR),
    match_entry(&ADJUST_SP_ADD),
    match_entry(&ADJUST_SP_SUB),
    match_entry(&LDR_LITERAL),
    match_entry(&LDR_REG),
    match_entry(&STR_REG),
    match_entry(&LDRH_REG),
    match_entry(&STRH_REG),
    match_entry(&LDRB_REG),
    match_entry(&STRB_REG),
    match_entry(&LDRSB_REG),
    match_entry(&LDRSH_REG),
    match_entry(&CMN),
    match_entry(&RSBS),
    match_entry(&CBZ),
    match_entry(&CBNZ),
    match_entry(&ADDW),
    match_entry(&SUBW),
    match_entry(&MOVW),
    match_entry(&MOVT),
    match_entry(&SDIV),
    match_entry(&UDIV),
    match_entry(&UBFX),
    match_entry(&SBFX),
    match_entry(&BFI),
    match_entry(&BFC),
    match_entry(&B_W),
    match_entry(&B_COND_W),
    match_entry(&PLD_IMM),
    match_entry(&MRS_PRIMASK),
    match_entry(&MSR_PRIMASK),
    match_entry(&MRS_CONTROL),
    match_entry(&MSR_CONTROL),
    match_entry(&MRS_MSP),
    match_entry(&MSR_MSP),
    match_entry(&MRS_PSP),
    match_entry(&MSR_PSP),
    match_entry(&MRS_APSR),
    match_entry(&MSR_APSR),
    match_entry(&MOV_W),
    match_entry(&MVN_W),
    match_entry(&AND_W),
    match_entry(&ORR_W),
    match_entry(&EOR_W),
    match_entry(&BIC_W),
    match_entry(&ORN_W),
    match_entry(&ADD_W),
    match_entry(&SUB_W),
    match_entry(&ADC_W),
    match_entry(&SBC_W),
    match_entry(&RSB_W),
    match_entry(&LDR_W),
    match_entry(&STR_W),
    match_entry(&LDRB_W),
    match_entry(&STRB_W),
    match_entry(&LDRH_W),
    match_entry(&STRH_W),
    match_entry(&LDRSB_W),
    match_entry(&LDRSH_W),
    match_entry(&LDR_LITERAL_W),
    // LDRT/STRT family — T4 P1U1W0 unprivileged load/store. Real
    // instructions (ARM "SEE LDRT"); identical semantics to the plain
    // offset form under the privileged-only model. See THUMB32_COVERAGE.md.
    match_entry(&LDRT),
    match_entry(&LDRBT),
    match_entry(&LDRHT),
    match_entry(&LDRSBT),
    match_entry(&LDRSHT),
    match_entry(&STRT),
    match_entry(&STRBT),
    match_entry(&STRHT),
    match_entry(&LDRB_LITERAL_W),
    match_entry(&LDRH_LITERAL_W),
    match_entry(&LDRSB_LITERAL_W),
    match_entry(&LDRSH_LITERAL_W),
    match_entry(&MRS_IPSR),
    match_entry(&MRS_EPSR),
    match_entry(&MRS_XPSR),
    match_entry(&MSR_XPSR),
    match_entry(&ANDS_W),
    match_entry(&ORRS_W),
    match_entry(&EORS_W),
    match_entry(&ADDS_W),
    match_entry(&SUBS_W),
    match_entry(&CMN_W),
    match_entry(&CMP_W),
    match_entry(&TST_W),
    match_entry(&TEQ_W),
    match_entry(&PLI_IMM),
    match_entry(&MOV_IMM_W),
    match_entry(&MVN_IMM_W),
    match_entry(&AND_IMM_W),
    match_entry(&ORR_IMM_W),
    match_entry(&EOR_IMM_W),
    match_entry(&BIC_IMM_W),
    // ORN.W / ORNS.W #imm12 — newly authored (the only modified-immediate
    // logic op without specs). Closes the Imm:Orn structural gap.
    match_entry(&ORN_IMM_W),
    match_entry(&ORN_IMM_W_ROT),
    match_entry(&ORNS_IMM_W),
    match_entry(&ORNS_IMM_W_ROT),
    match_entry(&ADD_IMM_W),
    match_entry(&SUB_IMM_W),
    match_entry(&ADC_IMM_W),
    match_entry(&SBC_IMM_W),
    match_entry(&RSB_IMM_W),
    match_entry(&TST_IMM_W),
    match_entry(&TEQ_IMM_W),
    match_entry(&CMN_IMM_W),
    match_entry(&CMP_IMM_W),
    match_entry(&LDR_NEG_W),
    match_entry(&LDRB_NEG_W),
    match_entry(&LDRH_NEG_W),
    match_entry(&LDRSB_NEG_W),
    match_entry(&LDRSH_NEG_W),
    match_entry(&STR_NEG_W),
    match_entry(&STRB_NEG_W),
    match_entry(&STRH_NEG_W),
    match_entry(&MOV_IMM_W_ROT),
    match_entry(&MVN_IMM_W_ROT),
    match_entry(&AND_IMM_W_ROT),
    match_entry(&ORR_IMM_W_ROT),
    match_entry(&EOR_IMM_W_ROT),
    match_entry(&BIC_IMM_W_ROT),
    match_entry(&ADD_IMM_W_ROT),
    match_entry(&SUB_IMM_W_ROT),
    match_entry(&ADC_IMM_W_ROT),
    match_entry(&SBC_IMM_W_ROT),
    match_entry(&RSB_IMM_W_ROT),
    match_entry(&TST_IMM_W_ROT),
    match_entry(&TEQ_IMM_W_ROT),
    match_entry(&CMN_IMM_W_ROT),
    match_entry(&CMP_IMM_W_ROT),
    match_entry(&MOVS_IMM_W),
    match_entry(&MVNS_IMM_W),
    match_entry(&ANDS_IMM_W),
    match_entry(&ORRS_IMM_W),
    match_entry(&EORS_IMM_W),
    match_entry(&BICS_IMM_W),
    match_entry(&ADDS_IMM_W),
    match_entry(&SUBS_IMM_W),
    match_entry(&ADCS_IMM_W),
    match_entry(&SBCS_IMM_W),
    match_entry(&RSBS_IMM_W),
    match_entry(&MOVS_IMM_W_ROT),
    match_entry(&MVNS_IMM_W_ROT),
    match_entry(&ANDS_IMM_W_ROT),
    match_entry(&ORRS_IMM_W_ROT),
    match_entry(&EORS_IMM_W_ROT),
    match_entry(&BICS_IMM_W_ROT),
    match_entry(&ADDS_IMM_W_ROT),
    match_entry(&SUBS_IMM_W_ROT),
    match_entry(&ADCS_IMM_W_ROT),
    match_entry(&SBCS_IMM_W_ROT),
    match_entry(&RSBS_IMM_W_ROT),
    match_entry(&BICS_W),
    match_entry(&ADCS_W),
    match_entry(&SBCS_W),
    match_entry(&RSBS_W),
    match_entry(&MOVS_W),
    match_entry(&MVNS_W),
    match_entry(&ORNS_W),
    match_entry(&LDR_REG_W),
    match_entry(&STR_REG_W),
    match_entry(&LDRB_REG_W),
    match_entry(&LDRH_REG_W),
    match_entry(&STRB_REG_W),
    match_entry(&STRH_REG_W),
    match_entry(&LDRSB_REG_W),
    match_entry(&LDRSH_REG_W),
    match_entry(&LDR_PRE_W),
    match_entry(&LDR_POST_W),
    match_entry(&STR_PRE_W),
    match_entry(&STR_POST_W),
    match_entry(&LDRB_PRE_W),
    match_entry(&LDRB_POST_W),
    match_entry(&LDRH_PRE_W),
    match_entry(&LDRH_POST_W),
    match_entry(&STRB_PRE_W),
    match_entry(&STRB_POST_W),
    match_entry(&STRH_PRE_W),
    match_entry(&STRH_POST_W),
    match_entry(&LDRSB_PRE_W),
    match_entry(&LDRSB_POST_W),
    match_entry(&LDRSH_PRE_W),
    match_entry(&LDRSH_POST_W),
    match_entry(&LDR_NEG_PRE_W),
    match_entry(&LDR_NEG_POST_W),
    match_entry(&STR_NEG_PRE_W),
    match_entry(&STR_NEG_POST_W),
    match_entry(&LDRB_NEG_PRE_W),
    match_entry(&LDRB_NEG_POST_W),
    match_entry(&LDRH_NEG_PRE_W),
    match_entry(&LDRH_NEG_POST_W),
    match_entry(&STRB_NEG_PRE_W),
    match_entry(&STRB_NEG_POST_W),
    match_entry(&STRH_NEG_PRE_W),
    match_entry(&STRH_NEG_POST_W),
    match_entry(&LDRSB_NEG_PRE_W),
    match_entry(&LDRSB_NEG_POST_W),
    match_entry(&LDRSH_NEG_PRE_W),
    match_entry(&LDRSH_NEG_POST_W),
    match_entry(&LSL_W_IMM),
    match_entry(&LSR_W_IMM),
    match_entry(&ASR_W_IMM),
    match_entry(&ROR_W_IMM),
    match_entry(&LSLS_W_IMM),
    match_entry(&LSRS_W_IMM),
    match_entry(&ASRS_W_IMM),
    match_entry(&RORS_W_IMM),
    match_entry(&ADD_W_LSL),
    match_entry(&SUB_W_LSL),
    match_entry(&AND_W_LSL),
    match_entry(&ORR_W_LSL),
    match_entry(&EOR_W_LSL),
    match_entry(&BIC_W_LSL),
    match_entry(&ADC_W_LSL),
    match_entry(&SBC_W_LSL),
    match_entry(&RSB_W_LSL),
    match_entry(&MVN_W_LSL),
    match_entry(&ORN_W_LSL),
    match_entry(&CMP_W_LSL),
    match_entry(&CMN_W_LSL),
    match_entry(&TST_W_LSL),
    match_entry(&TEQ_W_LSL),
    match_entry(&ADDS_W_LSL),
    match_entry(&SUBS_W_LSL),
    match_entry(&ANDS_W_LSL),
    match_entry(&ORRS_W_LSL),
    match_entry(&EORS_W_LSL),
    match_entry(&BICS_W_LSL),
    match_entry(&ADCS_W_LSL),
    match_entry(&SBCS_W_LSL),
    match_entry(&RSBS_W_LSL),
    match_entry(&MVNS_W_LSL),
    match_entry(&ORNS_W_LSL),
    match_entry(&ADD_W_LSR),
    match_entry(&ADD_W_ASR),
    match_entry(&ADD_W_ROR),
    match_entry(&SUB_W_LSR),
    match_entry(&SUB_W_ASR),
    match_entry(&SUB_W_ROR),
    match_entry(&AND_W_LSR),
    match_entry(&AND_W_ASR),
    match_entry(&AND_W_ROR),
    match_entry(&ORR_W_LSR),
    match_entry(&ORR_W_ASR),
    match_entry(&ORR_W_ROR),
    match_entry(&EOR_W_LSR),
    match_entry(&EOR_W_ASR),
    match_entry(&EOR_W_ROR),
    match_entry(&BIC_W_LSR),
    match_entry(&BIC_W_ASR),
    match_entry(&BIC_W_ROR),
    match_entry(&ADC_W_LSR),
    match_entry(&ADC_W_ASR),
    match_entry(&ADC_W_ROR),
    match_entry(&SBC_W_LSR),
    match_entry(&SBC_W_ASR),
    match_entry(&SBC_W_ROR),
    match_entry(&RSB_W_LSR),
    match_entry(&RSB_W_ASR),
    match_entry(&RSB_W_ROR),
    match_entry(&MVN_W_LSR),
    match_entry(&MVN_W_ASR),
    match_entry(&MVN_W_ROR),
    match_entry(&ORN_W_LSR),
    match_entry(&ORN_W_ASR),
    match_entry(&ORN_W_ROR),
    match_entry(&CMP_W_LSR),
    match_entry(&CMP_W_ASR),
    match_entry(&CMP_W_ROR),
    match_entry(&CMN_W_LSR),
    match_entry(&CMN_W_ASR),
    match_entry(&CMN_W_ROR),
    match_entry(&TST_W_LSR),
    match_entry(&TST_W_ASR),
    match_entry(&TST_W_ROR),
    match_entry(&TEQ_W_LSR),
    match_entry(&TEQ_W_ASR),
    match_entry(&TEQ_W_ROR),
    // S=1 (flag-setting) shifted-register forms with LSR/ASR/ROR. These
    // specs already exist in `isa_spec.rs` (macro-generated) and are
    // semantically proptest-verified in `isa_spec_runner.rs`, but were
    // never wired into this coverage list — so the decoder accepted them
    // while the matcher did not. Wiring closes the uniform ~213,109/op
    // S=1 LSR/ASR/ROR structural gap across all 11 binary/MVN ops
    // (≈2.1M words). The S=1 LSL form and all S=0 shift forms were
    // already covered. (See THUMB32_COVERAGE.md.)
    match_entry(&ADDS_W_LSR),
    match_entry(&ADDS_W_ASR),
    match_entry(&ADDS_W_ROR),
    match_entry(&SUBS_W_LSR),
    match_entry(&SUBS_W_ASR),
    match_entry(&SUBS_W_ROR),
    match_entry(&ADCS_W_LSR),
    match_entry(&ADCS_W_ASR),
    match_entry(&ADCS_W_ROR),
    match_entry(&SBCS_W_LSR),
    match_entry(&SBCS_W_ASR),
    match_entry(&SBCS_W_ROR),
    match_entry(&RSBS_W_LSR),
    match_entry(&RSBS_W_ASR),
    match_entry(&RSBS_W_ROR),
    match_entry(&ANDS_W_LSR),
    match_entry(&ANDS_W_ASR),
    match_entry(&ANDS_W_ROR),
    match_entry(&ORRS_W_LSR),
    match_entry(&ORRS_W_ASR),
    match_entry(&ORRS_W_ROR),
    match_entry(&EORS_W_LSR),
    match_entry(&EORS_W_ASR),
    match_entry(&EORS_W_ROR),
    match_entry(&BICS_W_LSR),
    match_entry(&BICS_W_ASR),
    match_entry(&BICS_W_ROR),
    match_entry(&ORNS_W_LSR),
    match_entry(&ORNS_W_ASR),
    match_entry(&ORNS_W_ROR),
    match_entry(&MVNS_W_LSR),
    match_entry(&MVNS_W_ASR),
    match_entry(&MVNS_W_ROR),
];

/// Diagnostic (not a gate): break the DataProcReg / DataProcImm
/// decoder-only gap down by `DataProcOp` and by whether a *non-baked*
/// register operand reaches a high register (13/14/15). This answers
/// whether these two selector buckets (≈58% of the whole Thumb-32 gap)
/// are dominated by register-domain *narrowing* (category [2], close by
/// annotating) or by genuinely unspecced sub-encodings (category [3],
/// close by writing specs).
///
/// "Baked" PC positions are excluded from the high-reg test so aliases
/// don't all read as high-reg: Mov/Mvn bake Rn=15, Tst/Teq/Cmn/Cmp bake
/// Rd=15.
#[test]
#[ignore = "exhaustive sweep diagnostic; run with --release --ignored --nocapture"]
fn thumb32_dataproc_gap_breakdown() {
    use essiun_rp2350::cpu::decode::DataProcOp;
    let prepared = prepare_matcher(ALL_RP2350_SPECS);
    let prefixes: Vec<u16> = (0u16..=0xFFFF).filter(|&hw| is_32bit_prefix(hw)).collect();

    // per op: (total gap, gap touching a non-baked high reg)
    let mut stats: std::collections::BTreeMap<String, (usize, usize)> =
        std::collections::BTreeMap::new();

    let baked_high = |op: DataProcOp, rd: u8, rn: u8, rm: Option<u8>| -> bool {
        let hi = |r: u8| r >= 13;
        match op {
            DataProcOp::Mov | DataProcOp::Mvn => hi(rd) || rm.map(hi).unwrap_or(false),
            DataProcOp::Tst | DataProcOp::Teq | DataProcOp::Cmp | DataProcOp::Cmn => {
                hi(rn) || rm.map(hi).unwrap_or(false)
            }
            _ => hi(rd) || hi(rn) || rm.map(hi).unwrap_or(false),
        }
    };

    for &hw1 in &prefixes {
        for hw2 in 0u16..=0xFFFF {
            let word = ((hw2 as u32) << 16) | (hw1 as u32);
            let Ok(decoded) = decode(hw1, Some(hw2)) else {
                continue;
            };
            let (kind, op, rd, rn, rm) = match decoded {
                DecodedInsn::DataProcImm { op, rd, rn, .. } => ("Imm", op, rd, rn, None),
                DecodedInsn::DataProcReg { op, rd, rn, rm, .. } => ("Reg", op, rd, rn, Some(rm)),
                _ => continue,
            };
            if matches_any_prepared(word, &prepared) {
                continue; // spec covers it; not a gap
            }
            let key = format!("{kind}:{op:?}");
            let e = stats.entry(key).or_default();
            e.0 += 1;
            if baked_high(op, rd, rn, rm) {
                e.1 += 1;
            }
        }
    }

    let mut tot = 0usize;
    let mut tot_hi = 0usize;
    println!("DataProc gap breakdown (op: total, high-reg, structural):");
    for (k, (total, hi)) in &stats {
        tot += total;
        tot_hi += hi;
        println!("  {k:<12} {total:>9}  hi={hi:>9}  struct={:>9}", total - hi);
    }
    println!(
        "TOTAL {tot} gap; {tot_hi} touch a non-baked high reg; \
         {} are all-low-reg (structural)",
        tot - tot_hi
    );
}

/// Pin down the uniform ~213,109/op structural gap in the
/// shifted-register data-processing form (see THUMB32_COVERAGE.md). For
/// `op == Add` with all-low registers (rd,rn,rm ≤ 12), bucket the
/// decoder-only words by `(setflags, shift_type, shift_amount)` to expose
/// exactly which shift configurations no spec models.
#[test]
#[ignore = "exhaustive sweep diagnostic; run with --release --ignored --nocapture"]
fn thumb32_dataproc_reg_shift_gap() {
    use essiun_rp2350::cpu::decode::{DataProcOp, ShiftType};
    let prepared = prepare_matcher(ALL_RP2350_SPECS);
    let prefixes: Vec<u16> = (0u16..=0xFFFF).filter(|&hw| is_32bit_prefix(hw)).collect();

    // (setflags, shift_type, shift_amount) -> count, for op=Add, all-low regs.
    let mut cfg: std::collections::BTreeMap<(bool, String, u8), usize> =
        std::collections::BTreeMap::new();

    for &hw1 in &prefixes {
        for hw2 in 0u16..=0xFFFF {
            let word = ((hw2 as u32) << 16) | (hw1 as u32);
            let Ok(DecodedInsn::DataProcReg {
                op: DataProcOp::Add,
                rd,
                rn,
                rm,
                shift_type,
                shift_amount,
                setflags,
            }) = decode(hw1, Some(hw2))
            else {
                continue;
            };
            if rd > 12 || rn > 12 || rm > 12 {
                continue;
            }
            if matches_any_prepared(word, &prepared) {
                continue;
            }
            let st = match shift_type {
                ShiftType::Lsl => "LSL",
                ShiftType::Lsr => "LSR",
                ShiftType::Asr => "ASR",
                ShiftType::Ror => "ROR",
            };
            *cfg.entry((setflags, st.to_string(), shift_amount))
                .or_default() += 1;
        }
    }

    let mut total = 0usize;
    println!("Add shifted-reg structural gap by (S, type, amount):");
    for ((s, st, amt), c) in &cfg {
        total += c;
        println!("  S={} {:<3} #{:<2} : {c}", *s as u8, st, amt);
    }
    println!("distinct configs: {}, total {total}", cfg.len());
}

/// Characterise the LoadStoreImm / LoadStoreReg / LoadStoreLiteral gap
/// (≈6.85M, the other big selector group): bucket by op + addressing mode
/// and by whether `rt`/`rn`/`rm` reaches a high register, to split
/// register-domain narrowing [2] from structural [3] (unspecced
/// addressing modes / op variants). See THUMB32_COVERAGE.md.
#[test]
#[ignore = "exhaustive sweep diagnostic; run with --release --ignored --nocapture"]
fn thumb32_loadstore_gap_breakdown() {
    let prepared = prepare_matcher(ALL_RP2350_SPECS);
    let prefixes: Vec<u16> = (0u16..=0xFFFF).filter(|&hw| is_32bit_prefix(hw)).collect();
    // key -> (total, high-reg)
    let mut stats: std::collections::BTreeMap<String, (usize, usize)> =
        std::collections::BTreeMap::new();
    let hi = |r: u8| r >= 13;

    for &hw1 in &prefixes {
        for hw2 in 0u16..=0xFFFF {
            let word = ((hw2 as u32) << 16) | (hw1 as u32);
            let Ok(decoded) = decode(hw1, Some(hw2)) else {
                continue;
            };
            let (key, high) = match decoded {
                DecodedInsn::LoadStoreImm {
                    op,
                    rt,
                    rn,
                    index,
                    wback,
                    ..
                } => (
                    format!("Imm:{op:?} idx={} wb={}", index as u8, wback as u8),
                    hi(rt) || hi(rn),
                ),
                DecodedInsn::LoadStoreReg { op, rt, rn, rm, .. } => {
                    (format!("Reg:{op:?}"), hi(rt) || hi(rn) || hi(rm))
                }
                DecodedInsn::LoadStoreLiteral { op, rt, .. } => (format!("Lit:{op:?}"), hi(rt)),
                _ => continue,
            };
            if matches_any_prepared(word, &prepared) {
                continue;
            }
            let e = stats.entry(key).or_default();
            e.0 += 1;
            if high {
                e.1 += 1;
            }
        }
    }

    let (mut tot, mut tot_hi) = (0usize, 0usize);
    println!("LoadStore gap (key: total, high-reg, structural):");
    for (k, (total, h)) in &stats {
        tot += total;
        tot_hi += h;
        println!("  {k:<22} {total:>8}  hi={h:>8}  struct={:>8}", total - h);
    }
    println!(
        "TOTAL {tot}; {tot_hi} high-reg [2]; {} structural [3]",
        tot - tot_hi
    );
}

/// Bisect the LoadStoreImm idx=1/wb=0 (offset, no-writeback) structural
/// gap by the raw Thumb-2 encoding form (T3 imm12 / T4 P:U:W), for
/// all-low-reg (rt,rn ≤ 12) decoder-only words. Pinpoints which offset
/// encoding family has no spec. See THUMB32_COVERAGE.md.
#[test]
#[ignore = "exhaustive sweep diagnostic; run with --release --ignored --nocapture"]
fn thumb32_loadstore_offset_bisect() {
    let prepared = prepare_matcher(ALL_RP2350_SPECS);
    let prefixes: Vec<u16> = (0u16..=0xFFFF).filter(|&hw| is_32bit_prefix(hw)).collect();
    let mut stats: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();

    for &hw1 in &prefixes {
        for hw2 in 0u16..=0xFFFF {
            let word = ((hw2 as u32) << 16) | (hw1 as u32);
            let Ok(DecodedInsn::LoadStoreImm {
                op,
                rt,
                rn,
                index,
                wback,
                ..
            }) = decode(hw1, Some(hw2))
            else {
                continue;
            };
            if !index || wback || rt > 12 || rn > 12 {
                continue;
            }
            if matches_any_prepared(word, &prepared) {
                continue;
            }
            // Derive the raw encoding form from the bits.
            let u_hw1 = (hw1 >> 7) & 1; // T3 selector (U=1)
            let t4 = (hw2 >> 11) & 1;
            let form = if u_hw1 == 1 {
                "T3 imm12 (+)".to_string()
            } else if t4 == 1 {
                let p = (hw2 >> 10) & 1;
                let u = (hw2 >> 9) & 1;
                let w = (hw2 >> 8) & 1;
                format!("T4 P{p}U{u}W{w}")
            } else {
                "T2-or-other".to_string()
            };
            *stats.entry(format!("{op:?} {form}")).or_default() += 1;
        }
    }
    let mut tot = 0;
    println!("LoadStoreImm idx=1/wb=0 structural gap by form (all-low-reg):");
    for (k, c) in &stats {
        tot += c;
        println!("  {k:<22} {c:>8}");
    }
    println!("TOTAL {tot}");
}

/// Exhaustive Thumb-32 decoder-vs-spec sweep — the 32-bit analogue of
/// [`match_word_agrees_with_decoder_on_thumb16`].
///
/// Iterates every structurally-valid 32-bit instruction word (each of
/// the 6144 Thumb-32 first-halfword prefixes × all 65536 second
/// halfwords ≈ 402M words) and compares the spec-derived matcher against
/// the hand-written decoder:
///
/// 1. **Spec ⊆ Decoder** — zero words may be matched by a spec but
///    rejected by the decoder (`Undefined`); that would be a spec
///    over-claim or matcher bug.
/// 2. **Decoder − Spec snapshot** — the decoder-only set is bucketed by
///    `InsnKind`, the precise measure of how far Thumb-2 spec coverage
///    is from saturation. When a spec lands that closes a gap, the count
///    drops and this test fails — refresh the snapshot below.
///
/// Marked `#[ignore]`: the sweep takes ~1–2 min in release. Run it on
/// demand or in nightly CI:
///   `cargo test -p essiun-rp2350 --release --test decoder_match_full \
///        match_word_agrees_with_decoder_on_thumb32 -- --ignored --nocapture`
#[test]
#[ignore = "exhaustive ~402M-word Thumb-32 sweep; run with --release --ignored"]
fn match_word_agrees_with_decoder_on_thumb32() {
    use std::time::Instant;
    let prepared = prepare_matcher(ALL_RP2350_SPECS);
    let prefixes: Vec<u16> = (0u16..=0xFFFF).filter(|&hw| is_32bit_prefix(hw)).collect();

    let mut spec_only_count: usize = 0;
    let mut spec_only_preview: Vec<u32> = Vec::new();
    let mut by_kind: std::collections::BTreeMap<InsnKind, usize> =
        std::collections::BTreeMap::new();

    let t0 = Instant::now();
    for &hw1 in &prefixes {
        for hw2 in 0u16..=0xFFFF {
            let word = ((hw2 as u32) << 16) | (hw1 as u32);
            let decoded = decode(hw1, Some(hw2)).ok();
            let is_undefined = matches!(decoded, Some(DecodedInsn::Undefined { .. }) | None);
            let matched = matches_any_prepared(word, &prepared);
            match (matched, is_undefined) {
                (true, true) => {
                    spec_only_count += 1;
                    if spec_only_preview.len() < 8 {
                        spec_only_preview.push(word);
                    }
                }
                (false, false) => {
                    if let Some(insn) = decoded {
                        *by_kind.entry(insn.kind()).or_default() += 1;
                    }
                }
                _ => {}
            }
        }
    }
    let dt = t0.elapsed();
    let total_gap: usize = by_kind.values().sum();
    println!(
        "Thumb-32 sweep done in {dt:?}: {} decoder-only words across {} kinds; \
         {spec_only_count} spec-over-claim words",
        total_gap,
        by_kind.len()
    );
    for (k, c) in &by_kind {
        println!("  {k:?}: {c}");
    }

    assert_eq!(
        spec_only_count,
        0,
        "spec matched but decoder Undefined ({spec_only_count} words; first 8: {:?}). \
         Either a spec is over-claiming or the matcher has a bug.",
        spec_only_preview
            .iter()
            .map(|w| format!("{w:08X}"))
            .collect::<Vec<_>>()
    );

    // Snapshot of the decoder-only Thumb-32 gap by `InsnKind`, measured
    // by a real sweep (2026-06, ALL_RP2350_SPECS = 300+ specs). Order =
    // `InsnKind` enum declaration (= `BTreeMap` iteration). Total =
    // 19,208,977 words (25,580,736 at first measurement; −2,058,927 from
    // wiring the S=1 LSR/ASR/ROR shifted-register specs; −1,384,448 from
    // authoring the ORN.W/ORNS.W #imm12 specs; −159,744 from authoring
    // LDRB/LDRH/LDRSB/LDRSH_LITERAL_W specs; −216,320 from authoring the
    // LDRT/STRT-family T4 P1U1W0 specs; −2,336,256 from widening 15 specs
    // to full raw imm12/imm8 domains; −216,064 from widening the
    // literal/pre/post families; −1,094 from the SDIV/UDIV LR-domain
    // widen, the RegisterExcluding PoC; −373,248 from the small-family LR
    // widen of MOVW/MOVT/ADDW/SUBW + BFI/BFC/UBFX/SBFX; −1,394,500 from
    // the DataProcReg shifted-register family LR-domain widen; −2,244,608
    // from the DataProcImm modified-immediate family LR-domain widen;
    // −1,015,808 from the Thumb-32 load/store family LR-domain widen).
    // Total now 14,179,719. This is
    // the precise distance from Thumb-2 spec saturation; closing a gap
    // drops a count and fails the test (a clean progress diff, not
    // silent drift).
    //
    // Each entry is tagged with the closure category that gap belongs to.
    // Tags reflect spec existence (grep `pub const <NAME>*: InstructionSpec`
    // in `isa_spec.rs`) plus decoder analysis:
    //
    //  [1] Fully unspecced opcode — no spec const exists. Closing = write
    //      the spec. Clz/Rbit: gap 4096 = 16³ (Rm × Rd × the hw2[3:0]
    //      *reserved copy of Rm* the decoder ignores). Per ARM ARM
    //      hw2[3:0] must equal Rm (else UNPREDICTABLE), so the decoder is
    //      permissive here: closing wants either a decoder narrowing
    //      (mirror of 6e0a907) so a single-Rm spec matches exactly, or a
    //      spec carrying `DecoderPermissive`. A design call, not pure grind.
    //  [2] Operand-domain narrowing on an already-specced insn. Do NOT
    //      treat the whole count as a permanent gap — audit each into:
    //        [2a] permanent architectural narrowing — the excluded
    //             encodings are ISA-UNPREDICTABLE (e.g. Rd = PC/SP). Keep
    //             and annotate with `RegisterDomainNarrowing` etc.
    //        [2b] deferred valid coverage — the excluded encodings are
    //             ISA-*valid* but the emulator/spec does not model them
    //             yet (e.g. Rd = LR(14); the DMB/DSB/ISB option field the
    //             executor no-ops; Mrs/Msr BASEPRI/FAULTMASK, deferred in
    //             execute.rs). These should be *widened later*, not frozen
    //             as permanent — label `SpecPortingPending`, not a
    //             narrowing. (smart-friend review, 2026-06)
    //      Most kinds below are mixed [2a/b]: their count contains both a
    //      permanent (PC/SP) slice and a widenable (LR / option / extra
    //      SYSm) slice, so the bisection is per-encoding work.
    //  [3] Decoder "selector" kind — the decoder emits a generic
    //      DataProcImm/DataProcReg/LoadStore* / PreloadHint variant; specs
    //      cover specific sub-encodings and the remaining sub-ops + domain
    //      edges are not yet modelled. The biggest reducible buckets;
    //      closing = enumerate the sub-ops and spec them (fan-out grind).
    let expected: &[(InsnKind, usize)] = &[
        (InsnKind::Mrs, 65432), // [2a/b] SYSm: reserved (perm) + BASEPRI/FAULTMASK (deferred)
        (InsnKind::Msr, 4018),  // [2a/b] SYSm: reserved (perm) + BASEPRI/FAULTMASK (deferred)
        (InsnKind::Dmb, 15),    // [2b] barrier option no-op → widenable
        (InsnKind::Dsb, 15),    // [2b] barrier option no-op → widenable
        (InsnKind::Isb, 15),    // [2b] barrier option no-op → widenable
        (InsnKind::MovwImm16, 131072), // [2a] Rd: SP/PC only (LR widened) ×imm16
        (InsnKind::MovtImm16, 131072), // [2a] Rd: SP/PC only (LR widened) ×imm16
        (InsnKind::AddwImm, 245760), // [2a] Rd/Rn: SP/PC only (LR widened)
        (InsnKind::SubwImm, 245760), // [2a] Rd/Rn: SP/PC only (LR widened)
        (InsnKind::DataProcImm, 4456448), // [2] now: SP/PC only (LR-domain widen applied to all 18 IMM_W_OPERANDS consts)
        (InsnKind::DataProcReg, 3347840), // [2]+[3]: mostly high-reg narrowing; struct remainder = S=0 LSR/ASR #32 + alias edges (S=1 LSR/ASR/ROR now wired; LR-domain widen applied)
        (InsnKind::Clz, 4096),            // [1] unspecced (decoder-permissive hw2[3:0])
        (InsnKind::Rbit, 4096),           // [1] unspecced (decoder-permissive hw2[3:0])
        (InsnKind::Sdiv, 1352), // [2a] SP/PC only (LR widened via RegisterExcluding) — SDIV
        (InsnKind::Udiv, 1352), // [2a] SP/PC only (LR widened via RegisterExcluding) — UDIV
        (InsnKind::Bfi, 456704), // [2a/b] Rd/Rn SP/PC (perm) + lsb/width edges (LR widened) — BFI
        (InsnKind::Bfc, 30208), // [2a/b] Rd SP/PC (perm) + lsb/width edges (LR widened) — BFC
        (InsnKind::Ubfx, 998400), // [2a/b] Rd/Rn SP/PC (perm) + lsb/width edges (LR widened) — UBFX
        (InsnKind::Sbfx, 998400), // [2a/b] Rd/Rn SP/PC (perm) + lsb/width edges (LR widened) — SBFX
        (InsnKind::LoadStoreImm, 2461696), // [2]: SP/PC only (LR-domain widen applied to T3/T4-neg/LDRT/STRT families)
        (InsnKind::LoadStoreReg, 112640),  // [3] selector: unspecced ld/st reg sub-forms
        (InsnKind::LoadStoreLiteral, 327680), // [2]+[3]: literal imm domains widened + LR-domain widen applied; remaining = SP/PC + U=0 forms (unauthored)
        (InsnKind::PreloadHint, 155648), // [3] selector: PLD/PLI variants beyond PLD_IMM/PLI_IMM
    ];
    let actual: Vec<(InsnKind, usize)> = by_kind.iter().map(|(k, v)| (*k, *v)).collect();
    let expected_kinds: Vec<(InsnKind, usize)> = expected.to_vec();
    if actual != expected_kinds {
        eprintln!("RP2350 decoder-only Thumb-32 snapshot drifted.");
        eprintln!("  actual: {actual:?}");
        panic!(
            "RP2350 Thumb-32 decoder-only snapshot mismatch. Update the \
             `expected` table in `match_word_agrees_with_decoder_on_thumb32`."
        );
    }
}

#[test]
fn match_set_size_visible() {
    println!("RP2350 spec count: {}", ALL_RP2350_SPECS.len());
    assert!(
        ALL_RP2350_SPECS.len() >= 200,
        "expected ~300 specs, got {}",
        ALL_RP2350_SPECS.len()
    );
}

/// Load-bearing check on `CoverageGapReason` annotations: every
/// annotation must correspond to a real narrowing in the spec it
/// decorates. Delegates to [`verify_match_entry_annotations`] so the
/// rule set lives in one place across all SoCs.
#[test]
fn annotations_match_spec_constraints() {
    for entry in ALL_RP2350_SPECS {
        if let Err(e) = verify_match_entry_annotations(entry) {
            panic!("spec {:?}: {}", e.spec_name, e.message);
        }
    }
}

/// Hard CI gate: the full RP2350 spec set must partition encoding
/// space without matcher-visible ambiguity.
///
/// Reaching zero relies on `validate_match_set` recognising both
/// disjoint `OperandKind` ranges and the operand-vs-baked-value case
/// (e.g. `Rn` operand on the plain-register form vs `Rn=15` baked into
/// the shifted-register form). If a future spec lands without proper
/// narrowing, this test fails with the offending pairs printed.
#[test]
fn full_match_set_is_unambiguous() {
    let errors = validate_match_set(ALL_RP2350_SPECS);
    if errors.is_empty() {
        return;
    }
    eprintln!("Found {} ambiguous spec pairs:", errors.len());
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
        "RP2350 spec set has {} ambiguous pairs (matcher-visible). \
         Either narrow operand domains, add a `match_guard`, or extend \
         `validate_match_set`'s disjointness reasoning.",
        errors.len()
    );
}

/// CI snapshot: the spec-matcher and the hand-written decoder must
/// agree on the entire Thumb-16 encoding space modulo a fixed,
/// documented gap.
///
/// Two invariants:
/// 1. **Spec ⊆ Decoder** — zero words may be matched by a spec but
///    rejected by the decoder (would be a spec over-claim or matcher
///    bug).
/// 2. **Decoder − Spec snapshot** — the current decoder-only set is
///    bucketed by `InsnKind`. Most entries are "Thumb-16 spec porting
///    in progress" (rp2350 inherits the M0+ Thumb-16 ISA but its spec
///    module is being ported incrementally) plus the architectural
///    exclusions also seen on rp2040 (BX/BLX high registers,
///    LDM/STM/PUSH/POP empty register list, BKPT/SVC).
///
/// When a spec lands that closes a gap, the corresponding count drops
/// and this test fails — refresh the snapshot below; the failure is a
/// clean diff of porting progress, not silent drift.
#[test]
fn match_word_agrees_with_decoder_on_thumb16() {
    let mut spec_only: Vec<u16> = Vec::new();
    let mut by_kind: std::collections::BTreeMap<InsnKind, usize> =
        std::collections::BTreeMap::new();

    for hw in 0u16..=0xFFFF {
        if is_32bit_prefix(hw) {
            continue;
        }
        let decoded = decode(hw, None).ok();
        let is_undefined = matches!(decoded, Some(DecodedInsn::Undefined { .. }) | None);
        let matched = match_word(hw as u32, ALL_RP2350_SPECS).is_some();

        match (matched, is_undefined) {
            (true, true) => spec_only.push(hw),
            (false, false) => {
                if let Ok(insn) = decode(hw, None) {
                    *by_kind.entry(insn.kind()).or_default() += 1;
                }
            }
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
            "spec matched but decoder Undefined ({} words; first 8: {:?}). \
             Either a spec is over-claiming or the matcher has a bug.",
            spec_only.len(),
            preview
        );
    }

    // Order matches the `InsnKind` enum declaration (= `BTreeMap`
    // iteration order). Each entry is `(InsnKind, count)`. The leading
    // comment on each block names *why* the gap exists.
    //
    // Architectural exclusions (mirrored from rp2040):
    //   AddRegHigh / CmpRegHigh / MovRegHigh : Rd/Rm > 12 excluded
    //   Bx / Blx                              : Rm > 12 + Thumb-target seed
    //   Ldm / Stm / Push / Pop                : empty register list excluded
    //   Svc / Bkpt                            : ExecuteUnimplemented
    //
    // Porting in progress (basic Thumb-16 specs not yet imported from rp2040):
    //   shift-by-immediate (LslImm/LsrImm/AsrImm)
    //   3-reg / imm3 add/sub
    //   imm8 mov/cmp/add/sub
    //   reg-form shift (LslReg/LsrReg/AsrReg/RorReg)
    //   Rev16
    //   imm5 load/stores (Str/Ldr Imm, byte/halfword/SP-rel)
    //   AddSpImm
    //   Cpsie/Cpsid (M33-only encodings)
    //   It (Cortex-M33 IT block) — M33-only
    //   Nop hint variants
    // Aliases for the typed `CoverageGapReason` reasons used below.
    let reg_d_or_m = CoverageGapReason::RegisterDomainNarrowing { operand: "Rd|Rm" };
    let reg_rm = CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" };
    let port = CoverageGapReason::SpecPortingPending;
    let unimpl = CoverageGapReason::ExecuteUnimplemented;
    let empty_list = CoverageGapReason::EmptyRegisterListExcluded;
    let expected: &[(InsnKind, usize, CoverageGapReason)] = &[
        (InsnKind::AddRegHigh, 87, reg_d_or_m),
        (InsnKind::CmpRegHigh, 87, reg_d_or_m),
        (InsnKind::MovRegHigh, 87, reg_d_or_m),
        (InsnKind::Ldm, 8, empty_list),
        (InsnKind::Stm, 8, empty_list),
        (InsnKind::Push, 1, empty_list),
        (InsnKind::Pop, 1, empty_list),
        (InsnKind::Bx, 115, reg_rm),
        (InsnKind::Blx, 115, reg_rm),
        (InsnKind::Svc, 256, unimpl),
        (InsnKind::Bkpt, 256, unimpl),
        (InsnKind::It, 240, unimpl),
        (InsnKind::Cpsie, 1, port),
        (InsnKind::Cpsid, 1, port),
    ];
    let actual: Vec<(InsnKind, usize)> = by_kind.iter().map(|(k, v)| (*k, *v)).collect();
    let expected_kinds: Vec<(InsnKind, usize)> =
        expected.iter().map(|(k, c, _)| (*k, *c)).collect();
    let total_actual: usize = actual.iter().map(|(_, c)| c).sum();
    let total_expected: usize = expected_kinds.iter().map(|(_, c)| c).sum();

    if actual != expected_kinds {
        eprintln!("RP2350 decoder-only Thumb-16 snapshot drifted.");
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
            "RP2350 decoder-only snapshot mismatch. If a spec coverage gap \
             closed (or a new decoder variant landed), update the `expected` \
             table in `decoder_match_full.rs`."
        );
    }
}
