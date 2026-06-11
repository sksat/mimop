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
    CoverageGapReason, MatchEntry, match_word, matches_any_prepared, prepare_matcher,
    validate_match_set, verify_match_entry_annotations,
};
use essiun_rp2350::cpu::decode::{DecodedInsn, InsnKind, decode, is_32bit_prefix};
use essiun_rp2350::cpu::state::CpuState;
use essiun_rp2350::isa_spec::*;

/// The full RP2350 match set, flattened from the per-family
/// `*_MATCH_ENTRIES` consts that live in `src/isa_spec/` next to their
/// specs (S-D1) — a spec added without matcher wiring is now visible in
/// the same file/diff as the spec itself.
fn all_rp2350_specs() -> Vec<MatchEntry<CpuState>> {
    RP2350_MATCH_ENTRY_FAMILIES
        .iter()
        .flat_map(|family| family.iter().copied())
        .collect()
}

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
    let all = all_rp2350_specs();
    let prepared = prepare_matcher(&all);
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
    let all = all_rp2350_specs();
    let prepared = prepare_matcher(&all);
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
    let all = all_rp2350_specs();
    let prepared = prepare_matcher(&all);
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
    let all = all_rp2350_specs();
    let prepared = prepare_matcher(&all);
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
    let all = all_rp2350_specs();
    let prepared = prepare_matcher(&all);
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
    // by a real sweep (2026-06, full match set = 300+ specs). Order =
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
        (InsnKind::DataProcReg, 3292568), // [2]+[3]: high-reg narrowing + small alias edges (S=0 LSR/ASR #32 family authored — {op}_W_{LSR,ASR}32 ×11; S=1 wired earlier; LR-domain widen applied)
        (InsnKind::Clz, 4096),            // [1] unspecced (decoder-permissive hw2[3:0])
        (InsnKind::Rbit, 4096),           // [1] unspecced (decoder-permissive hw2[3:0])
        (InsnKind::Sdiv, 1352), // [2a] SP/PC only (LR widened via RegisterExcluding) — SDIV
        (InsnKind::Udiv, 1352), // [2a] SP/PC only (LR widened via RegisterExcluding) — UDIV
        (InsnKind::Bfi, 456704), // [2a/b] Rd/Rn SP/PC (perm) + lsb/width edges (LR widened) — BFI
        (InsnKind::Bfc, 30208), // [2a/b] Rd SP/PC (perm) + lsb/width edges (LR widened) — BFC
        (InsnKind::Ubfx, 998400), // [2a/b] Rd/Rn SP/PC (perm) + lsb/width edges (LR widened) — UBFX
        (InsnKind::Sbfx, 998400), // [2a/b] Rd/Rn SP/PC (perm) + lsb/width edges (LR widened) — SBFX
        (InsnKind::LoadStoreImm, 2461696), // [2]: SP/PC only (LR-domain widen applied to T3/T4-neg/LDRT/STRT families)
        (InsnKind::LoadStoreReg, 27392), // [2a] only: Rt/Rn/Rm widened to the T32 general domain with alias-aware seeding. Residual = SP in any slot + Rm=PC (856 × 4 imm2 × 8 ops) — fully accounted
        (InsnKind::LoadStoreLiteral, 41520), // [2a] only: U=0 family authored (LDR{,B,H,SB,SH}_LITERAL_NEG_W). Residual = Rt=SP 40,960 + imm12<8 self-read exclusion 560 (annotated ImmediateRangeNarrowing) — fully accounted
        (InsnKind::PreloadHint, 120), // [2a] only: literal/neg-imm8/register forms authored + PRELOAD_RESERVED guarded catch-all. Residual = Rm=PC on the register forms (60 × 2, annotated RegisterDomainNarrowing) — fully accounted
    ];
    let actual: Vec<(InsnKind, usize)> = by_kind.iter().map(|(k, v)| (*k, *v)).collect();
    let expected_kinds: Vec<(InsnKind, usize)> = expected.to_vec();
    if actual != expected_kinds {
        eprintln!("RP2350 decoder-only Thumb-32 snapshot drifted.");
        print_snapshot_drift(&expected_kinds, &actual);
        panic!(
            "RP2350 Thumb-32 decoder-only snapshot mismatch. Update the \
             `expected` table in `match_word_agrees_with_decoder_on_thumb32` \
             (paste-ready rows printed above; keep the [1]/[2]/[3] closure \
             comments from the old rows)."
        );
    }
}

/// On snapshot drift, print a per-kind delta plus the actual table as
/// paste-ready `(InsnKind::Xxx, N),` rows (S-D3) so updating the
/// `expected` table is copy-paste instead of hand-transcription.
fn print_snapshot_drift(expected: &[(InsnKind, usize)], actual: &[(InsnKind, usize)]) {
    use std::collections::{BTreeMap, BTreeSet};
    let exp: BTreeMap<_, _> = expected.iter().copied().collect();
    let act: BTreeMap<_, _> = actual.iter().copied().collect();
    eprintln!("  per-kind delta (actual - expected):");
    for kind in exp.keys().chain(act.keys()).collect::<BTreeSet<_>>() {
        let e = exp.get(kind).copied().unwrap_or(0);
        let a = act.get(kind).copied().unwrap_or(0);
        if e != a {
            eprintln!("    {kind:?}: {e} -> {a} ({:+})", a as i64 - e as i64);
        }
    }
    let total_e: usize = exp.values().sum();
    let total_a: usize = act.values().sum();
    eprintln!(
        "  total: {total_e} -> {total_a} ({:+})",
        total_a as i64 - total_e as i64
    );
    eprintln!("  paste-ready actual table:");
    for (kind, count) in actual {
        eprintln!("        (InsnKind::{kind:?}, {count}),");
    }
}

#[test]
fn match_set_size_visible() {
    let all = all_rp2350_specs();
    println!("RP2350 spec count: {}", all.len());
    assert!(all.len() >= 200, "expected ~300 specs, got {}", all.len());
}

/// Load-bearing check on `CoverageGapReason` annotations: every
/// annotation must correspond to a real narrowing in the spec it
/// decorates. Delegates to [`verify_match_entry_annotations`] so the
/// rule set lives in one place across all SoCs.
#[test]
fn annotations_match_spec_constraints() {
    for entry in &all_rp2350_specs() {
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
    let all = all_rp2350_specs();
    let errors = validate_match_set(&all);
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
    let all = all_rp2350_specs();
    let mut spec_only: Vec<u16> = Vec::new();
    let mut by_kind: std::collections::BTreeMap<InsnKind, usize> =
        std::collections::BTreeMap::new();

    for hw in 0u16..=0xFFFF {
        if is_32bit_prefix(hw) {
            continue;
        }
        let decoded = decode(hw, None).ok();
        let is_undefined = matches!(decoded, Some(DecodedInsn::Undefined { .. }) | None);
        let matched = match_word(hw as u32, &all).is_some();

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
        print_snapshot_drift(&expected_kinds, &actual);
        panic!(
            "RP2350 decoder-only snapshot mismatch. If a spec coverage gap \
             closed (or a new decoder variant landed), update the `expected` \
             table in `decoder_match_full.rs` (paste-ready rows printed \
             above; re-attach the per-row reason fns)."
        );
    }
}
