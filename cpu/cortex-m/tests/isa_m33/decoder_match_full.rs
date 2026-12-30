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

use crate::CpuState;
use crate::SecureM33;
use crate::isa_spec::*;
use mimop_cortex_m::v7m::CortexM3;
use mimop_cortex_m::v7m::CortexM4F;
use mimop_cortex_m::v7m::decode::{DecodedInsn, InsnKind, decode, is_32bit_prefix};
use mimop_cortex_m::v7m::decode_cache::decode_for;
use mimop_cortex_m::v7m::dsp::DspInsn;
use mimop_testkit::isa_spec::matcher::{
    CoverageGapReason, GapClass, MatchEntry, classify_gap_word, match_word, matches_any_prepared,
    prepare_matcher, validate_match_set, verify_match_entry_annotations,
};

/// Encoding classes from DDI 0553B.g C2.2.1/C2.2.2/C2.3 (load
/// acquire/store release, TT, SG, BXNS/BLXNS, special-register moves,
/// FPv5) and DDI 0403E.e A5.2/A5.3.6/A7 (shared v7-M neighbours).
/// Classification depends only on encoding bits, never on decoder variants.
fn profile_only_class(hw1: u16, hw2: Option<u16>) -> Option<&'static str> {
    let Some(hw2) = hw2 else {
        return ((hw1 & 0xff00) == 0x4700 && hw1 & 7 != 0).then_some("BXNS/BLXNS");
    };
    if hw1 & 0xffe0 == 0xec20 && hw2 == 0x0a00 {
        return Some("VLSTM/VLLDM");
    }
    if hw1 == 0xe97f && hw2 == 0xe97f {
        return Some("SG");
    }
    if (hw1 & 0xffe0) == 0xe8c0 && (hw2 & 0x0f00) == 0x0f00 {
        let op3 = (hw2 >> 4) & 15;
        if matches!(op3, 8..=10 | 12..=14) {
            return Some("acquire/release");
        }
    }
    if (hw1 & 0xfff0) == 0xe840 && (hw2 & 0xf03f) == 0xf000 {
        return Some("TT");
    }
    if ((hw1 & 0xfff0) == 0xf3e0 && hw2 & 0xf000 == 0x8000
        || (hw1 & 0xfff0) == 0xf380 && hw2 & 0xf300 == 0x8000)
        && hw2 & 0x80 != 0
    {
        return Some("SYSm_NS");
    }
    if (hw1 & 0xff00) == 0xfe00 && hw2 & 0x0f10 == 0x0a00 {
        if hw1 & 0x80 == 0 {
            return Some("VSEL");
        }
        if hw1 & 0x30 == 0 {
            return Some("VMAXNM/VMINNM");
        }
        if hw1 & 0x3c == 0x38 || hw1 & 0x3c == 0x3c {
            return Some("VRINT/VCVT directed");
        }
    }
    // VRINTX has op (hw2 bit 7) == 0; with op == 1 that slot is the
    // double/single VCVT, which is not an FPv5 addition.
    if (hw1 & 0xffbe) == 0xeeb6 && hw2 & 0x0f50 == 0x0a40 && (hw1 & 1 == 0 || hw2 & 0x80 == 0) {
        return Some("VRINTR/Z/X");
    }
    None
}

/// DDI 0403E A5.3. Operand restrictions within these rows can only
/// make an encoding undefined, so need no separate register checks.
fn v7em_only(first: u16, second: u16) -> bool {
    let op = (first >> 4) & 15;
    let sub = (second >> 4) & 15;
    match first >> 8 {
        0xea => op == 12 && second & 0x8010 == 0,             // PKH
        0xf3 => matches!(op, 2 | 10) && second & 0xf0f0 == 0, // SAT16
        0xfa if second >> 12 == 15 => match op {
            0..=5 => (8..=11).contains(&sub) && (matches!(op, 2 | 3) || first & 15 != 15),
            8..=15 if sub < 8 => !matches!(op, 11 | 15) && sub & 3 != 3, // parallel
            8 => (8..=11).contains(&sub),                                // QADD family
            10 => sub == 8,                                              // SEL
            _ => false,
        },
        0xfb => matches!(
            (op, sub),
            (1, 0..=3) | (2..=6, 0..=1) | (7, 0) // multiply and absolute difference
            | (12, 8..=13) | (13, 12..=13) | (14, 6)
        ), // long multiply
        _ => false,
    }
}

#[test]
#[ignore = "exhaustive profile admission sweep; run in release"]
fn exhaustive_profile_admission_oracle() {
    use std::collections::BTreeMap;
    use std::time::Instant;
    let start = Instant::now();
    let check = |hw1, hw2: Option<u16>, counts: &mut BTreeMap<&'static str, u64>| {
        let neutral = decode(hw1, hw2).unwrap();
        assert_eq!(
            decode_for::<SecureM33>(hw1, hw2).unwrap(),
            neutral,
            "M33 {hw1:04x} {hw2:?}"
        );
        let class = profile_only_class(hw1, hw2);
        let expected = match class {
            Some(class) if !matches!(neutral, DecodedInsn::Undefined { .. }) => {
                *counts.entry(class).or_default() += 1;
                DecodedInsn::Undefined { halfword: hw1 }
            }
            _ => neutral,
        };
        let m4f = decode_for::<CortexM4F>(hw1, hw2).unwrap();
        assert_eq!(m4f, expected, "M4F {hw1:04x} {hw2:?} class={class:?}");
        let m3 = match hw2 {
            Some(second) if hw1 & 0xffe0 == 0xec20 && second == 0x0a00 => {
                DecodedInsn::Undefined { halfword: hw1 } // VLSTM/VLLDM
            }
            Some(second) if hw1 & 0xec00 == 0xec00 && matches!((second >> 8) & 15, 10 | 11) => {
                DecodedInsn::CoprocStub {
                    rt: None,
                    rt2: None,
                }
            }
            Some(second) if v7em_only(hw1, second) => DecodedInsn::Undefined { halfword: hw1 },
            _ => m4f,
        };
        assert_eq!(
            decode_for::<CortexM3>(hw1, hw2).unwrap(),
            m3,
            "M3 {hw1:04x} {hw2:04x?}"
        );
    };
    let mut totals = BTreeMap::new();
    for hw1 in 0u16..=u16::MAX {
        if !is_32bit_prefix(hw1) {
            check(hw1, None, &mut totals);
        }
    }
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|worker| {
                let check = &check;
                scope.spawn(move || {
                    let mut counts = BTreeMap::new();
                    for hw1 in (0u16..=u16::MAX).filter(|&hw| is_32bit_prefix(hw)) {
                        if usize::from(hw1) % 4 != worker {
                            continue;
                        }
                        for hw2 in 0u16..=u16::MAX {
                            check(hw1, Some(hw2), &mut counts);
                        }
                    }
                    counts
                })
            })
            .collect();
        for worker in workers {
            for (class, count) in worker.join().unwrap() {
                *totals.entry(class).or_default() += count;
            }
        }
    });
    for (class, count) in totals {
        println!("{class}: {count}");
    }
    println!("profile admission sweep: {:.2?}", start.elapsed());
}

/// The full RP2350 match set, flattened from the per-family
/// `*_MATCH_ENTRIES` consts that live in `cpu/cortex-m/tests/isa_m33/isa_spec/` next to their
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
    use mimop_cortex_m::v7m::decode::DataProcOp;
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
/// decoder-only words by `(setflags, shift, amount)` to expose
/// exactly which shift configurations no spec models.
#[test]
#[ignore = "exhaustive sweep diagnostic; run with --release --ignored --nocapture"]
fn thumb32_dataproc_reg_shift_gap() {
    use mimop_cortex_m::v7m::decode::{DataProcOp, ImmShift};
    let all = all_rp2350_specs();
    let prepared = prepare_matcher(&all);
    let prefixes: Vec<u16> = (0u16..=0xFFFF).filter(|&hw| is_32bit_prefix(hw)).collect();

    // (setflags, shift, amount) -> count, for op=Add, all-low regs.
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
                shift,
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
            let imm5 = (((hw2 >> 12) & 7) << 2 | ((hw2 >> 6) & 3)) as u8;
            let expected = match ((hw2 >> 4) & 3, imm5) {
                (0, 0) => ImmShift::None,
                (0, n) => ImmShift::Lsl(n),
                (1, 0) => ImmShift::Lsr(32),
                (1, n) => ImmShift::Lsr(n),
                (2, 0) => ImmShift::Asr(32),
                (2, n) => ImmShift::Asr(n),
                (3, 0) => ImmShift::Rrx,
                (3, n) => ImmShift::Ror(n),
                _ => unreachable!(),
            };
            assert_eq!(shift, expected, "word={word:#010x}");
            let (st, shift_amount) = match shift {
                ImmShift::None => ("LSL", 0),
                ImmShift::Lsl(n) => ("LSL", n),
                ImmShift::Lsr(n) => ("LSR", n),
                ImmShift::Asr(n) => ("ASR", n),
                ImmShift::Ror(n) => ("ROR", n),
                ImmShift::Rrx => ("RRX", 1),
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
///   `cargo test -p mimop-cortex-m --release --test isa_m33 \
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
    let mut by_kind_class: std::collections::BTreeMap<(InsnKind, GapClass), usize> =
        std::collections::BTreeMap::new();
    let mut structural_slices: std::collections::BTreeMap<&'static str, usize> =
        std::collections::BTreeMap::new();
    let mut unlabeled_structural: usize = 0;
    let mut unlabeled_preview: Vec<u32> = Vec::new();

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
                        let class = classify_gap_word(word, &prepared);
                        *by_kind_class.entry((insn.kind(), class)).or_default() += 1;
                        if class == GapClass::Structural {
                            match structural_slice(&insn) {
                                Some(slice) => *structural_slices.entry(slice).or_default() += 1,
                                None => {
                                    unlabeled_structural += 1;
                                    if unlabeled_preview.len() < 8 {
                                        unlabeled_preview.push(word);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let dt = t0.elapsed();
    let total_gap: usize = by_kind_class.values().sum();
    println!(
        "Thumb-32 sweep done in {dt:?}: {total_gap} decoder-only words; \
         {spec_only_count} spec-over-claim words"
    );
    println!("  per-kind gap classification:");
    for ((k, c), n) in &by_kind_class {
        println!("    {k:?} / {c:?}: {n}");
    }
    println!("  structural slices:");
    for (slice, n) in &structural_slices {
        println!("    {n:>8}  {slice}");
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

    // Derived accounting invariant (replaces the hand-maintained per-kind
    // snapshot table): every gap word must be attributable —
    //   * NarrowedRegister/Immediate/Mixed: rejected purely by a spec's
    //     operand-domain exclusions (classify_gap_word proves the failing
    //     entry's mask/pattern + guard accept the word), or
    //   * a STRUCTURAL_ALLOWLIST slice: an explicitly reasoned [2b]/HIL
    //     deferral, pinned by exact count below.
    // Anything else fails the gate.
    assert_eq!(
        unlabeled_structural,
        0,
        "unlabeled structural gap words (first 8: {:?}) — either author specs, \
         add a reasoned STRUCTURAL_ALLOWLIST slice, or fix the decoder.",
        unlabeled_preview
            .iter()
            .map(|w| format!("{w:08X}"))
            .collect::<Vec<_>>()
    );

    let measured: Vec<(&str, usize)> = structural_slices.iter().map(|(s, n)| (*s, *n)).collect();
    let expected: Vec<(&str, usize)> = STRUCTURAL_ALLOWLIST.to_vec();
    assert_eq!(
        measured, expected,
        "structural allowlist drifted — update STRUCTURAL_ALLOWLIST \
         (measured values printed above) and record the change in \
         THUMB32_COVERAGE.md."
    );
}

/// Reasoned [2b]/HIL structural deferrals, pinned by exact word count.
/// BTreeMap iteration order (slice-label lexicographic).
///
/// **Composition of the bitfield slices (S-4 follow-up ②)**: the
/// bfi/bfc/ubfx/sbfx slices now include both the don't-care-decoder-bit
/// region (hw1 `i` bit and hw2 bit 5 free in the decoder, must-be-zero
/// in the spec — should-be-zero violations the decoder ignores; policy
/// kind 2 territory) AND the matcher-guard-rejected `lsb+width > 32` /
/// `msb < lsb` UNPREDICTABLE encodings. Bfi/Bfc only the former (the
/// decoder rejects msb<lsb to Undefined, so they never reach the slice);
/// Ubfx/Sbfx both (the decoder accepts UNPREDICTABLE permissively, so
/// the guard contributes ~127k extra structural words per kind).
const STRUCTURAL_ALLOWLIST: &[(&str, usize)] = &[
    ("bfc: lsb/width edge encodings (deferred [2b])", 25_344),
    ("bfi: lsb/width edge encodings (deferred [2b])", 380_160),
    ("clz: reserved-copy mismatch (HIL-gated)", 4_096),
    (
        "coproc: MCR/MRC/MCRR/MRRC/CDP{2} lossless decode, spec pending (Phase R-4)",
        33_030_144,
    ),
    (
        "coproc: residual stub — LDC/STC, reserved op1 rows (Phase R-4)",
        84_410_368,
    ),
    (
        "dsp: PKHBT/PKHTB + SXT(A)B16/UXT(A)B16, decode-only, spec pending (R-4)",
        199_136,
    ),
    (
        "dsp: QADD/QSUB/QDADD/QDSUB + SSAT16/USAT16, decode-only, spec pending (R-4)",
        17_248,
    ),
    (
        "dsp: SEL / USAD8 / USADA8, decode-only, spec pending (R-4)",
        43_904,
    ),
    (
        "dsp: SMMUL/SMMLA/SMMLS{R}, decode-only, spec pending (R-4)",
        159_152,
    ),
    (
        "dsp: SMUAD/SMUSD/SMLAD/SMLSD/SMLALD/SMLSLD, decode-only, spec pending (R-4)",
        307_328,
    ),
    (
        "dsp: SMUL/SMLA<x><y>, SMULW/SMLAW<y>, SMLAL<x><y>, decode-only, spec pending (R-4)",
        389_648,
    ),
    (
        "dsp: parallel add/subtract, decode-only, spec pending (R-4)",
        98_784,
    ),
    ("rbit: reserved-copy mismatch (HIL-gated)", 4_096),
    ("sbfx: lsb/width edge encodings (deferred [2b])", 913_408),
    (
        "t32-int: LDM/STM.W incl. PUSH.W/POP.W, decode-only, spec pending (R-4)",
        1_890_548,
    ),
    (
        "t32-int: LDRD/STRD imm + LDRD literal, decode-only, spec pending (R-4)",
        8_042_496,
    ),
    (
        "t32-int: MUL/MLA/MLS + long multiply, decode-only, spec pending (R-4)",
        257_936,
    ),
    ("t32-int: SG, decode-only, spec pending (R-4)", 1),
    (
        "t32-int: SSAT/USAT, decode-only, spec pending (R-4)",
        790_272,
    ),
    (
        "t32-int: TBB/TBH + TT, decode-only, spec pending (R-4)",
        1_260,
    ),
    (
        "t32-int: exclusives + acquire/release, decode-only, spec pending (R-4)",
        721_098,
    ),
    (
        "t32-int: reg shift / extend / REV.W, decode-only, spec pending (R-4)",
        69_580,
    ),
    ("ubfx: lsb/width edge encodings (deferred [2b])", 913_408),
    (
        "vfp: FPv5-SP single-precision decode, spec pending (FPU PoC)",
        1_615_748,
    ),
];

/// Attribute a structural gap word to a reasoned deferral slice.
/// `None` = unexplained (fails the gate).
fn structural_slice(insn: &DecodedInsn) -> Option<&'static str> {
    match insn {
        // CONSTRAINED UNPREDICTABLE reserved-copy mismatch (hw2[3:0] != Rm);
        // on hold pending Pico 2 HIL evidence (manifest: policy kind 2).
        DecodedInsn::Clz { .. } => Some("clz: reserved-copy mismatch (HIL-gated)"),
        DecodedInsn::Rbit { .. } => Some("rbit: reserved-copy mismatch (HIL-gated)"),
        // The bitfield specs encode lsb/width with split field layouts; the
        // edge encodings (lsb+width > 32 etc.) don't even pattern-match, so
        // they land structural rather than immediate-narrowed. Spec widen is
        // a deferred [2b] item (manifest).
        //
        // NOTE: Mrs/Msr/Dmb/Dsb/Isb gap words classify as NarrowedImmediate
        // not because their specs narrow sysm/option (those are *baked into
        // the base*, not encoded operands), but because B<cond>.W (T3) has a
        // loose mask (0xD000_F800) that also accepts these encodings and its
        // `cond` operand is narrowed to 0..=13 (excluding cond=14 = AL/B.W
        // T4 alias, cond=15 = secondary-class marker). The
        // `ImmediateRangeNarrowing { operand: "cond" }` annotation on
        // B_COND_W backs the classification — see THUMB32_COVERAGE.md
        // Follow-up ①.
        DecodedInsn::Bfi { .. } => Some("bfi: lsb/width edge encodings (deferred [2b])"),
        DecodedInsn::Bfc { .. } => Some("bfc: lsb/width edge encodings (deferred [2b])"),
        DecodedInsn::Ubfx { .. } => Some("ubfx: lsb/width edge encodings (deferred [2b])"),
        DecodedInsn::Sbfx { .. } => Some("sbfx: lsb/width edge encodings (deferred [2b])"),
        // Coprocessor / FPU / Advanced SIMD encoding space
        // ((hw1 & 0xEC00) == 0xEC00: 2048 hw1 prefixes × 65,536 hw2 =
        // 134,217,728 words) has no isa_spec coverage yet. The words the
        // decoder accepts are split into three pinned slices so any
        // decoder refinement moves an exact count; the remaining
        // 15,161,468 words decode as `Undefined` and are not gap words:
        //
        //   33,030,144 lossless + 84,410,368 stub + 1,615,748 vfp
        //     + 15,161,468 Undefined = 134,217,728
        //
        // * Non-FP (coproc ∉ {10, 11}) MCR/MRC/MCRR/MRRC/CDP and their `2`
        //   forms decode losslessly since Phase R-4 coproc Step 0 and run
        //   behind the CPACR gate: (64 MCRR/MRRC + 512 MCR/MRC/CDP hw1
        //   prefixes) × 14 non-FP coprocessor numbers × 4,096 = 33,030,144.
        //   Per-instruction specs are the remaining R-4 item.
        // * The residual silent CoprocStub, non-FP coprocessors only:
        //   LDC/STC (op1 = 0xxxxx minus MCRR/MRRC, incl. the reserved
        //   00000x row: 30 op1 values) and the reserved op1 = 11xxxx row
        //   (16 values): (30 + 16) × 16 × 2 (T) = 1,472 hw1 prefixes × 14
        //   coprocessors × 4,096 = 84,410,368. VLSTM/VLLDM (hw1 =
        //   EC2x/EC3x, CP10: 32 × 4,096 = 131,072) left the stub: they are
        //   Secure-only (30 T1 encodings). Since the FPv5-SP-D16 completeness work every
        //   CP10/CP11 word is a VFP variant or `Undefined` (the T = 1
        //   FpStub is gone).
        // * The FPv5-SP-D16 instructions (F1-F5, the 2/3-register groups
        //   and `cpu::fp`: VLDR/VSTR.64, VLDM/VSTM/VPUSH/VPOP/FLDMX/FSTMX,
        //   64-bit and scalar VMOV, fixed-point VCVT, VCVTR, VCVTB/VCVTT,
        //   VRINT*, VCVT{A,N,P,M}, VSEL, VMAXNM/VMINNM). Measured per kind
        //   by the sweep; the completeness work moved it from 1,038,400 to
        //   1,618,397 (+578,973 new kinds, +1,024 CP11 scalar VMOV words
        //   that decode as VmovSingleReg: 64 hw1 × 16 Rt, hw2[3:0] SBZ).
        //   The R-4 residual sweep then made 64-bit VMOV with Rt/Rt2 = SP
        //   (UNPREDICTABLE in T32) `Undefined`: −2,679 = (29 write + 28
        //   read Rt/Rt2 pairs involving SP) × 47 Dm/Sm:Sm1 operands →
        //   1,615,748.
        DecodedInsn::Mcr { .. }
        | DecodedInsn::Mrc { .. }
        | DecodedInsn::Mcrr { .. }
        | DecodedInsn::Mrrc { .. }
        | DecodedInsn::Cdp { .. } => {
            Some("coproc: MCR/MRC/MCRR/MRRC/CDP{2} lossless decode, spec pending (Phase R-4)")
        }
        DecodedInsn::CoprocStub { .. } => {
            Some("coproc: residual stub — LDC/STC, reserved op1 rows (Phase R-4)")
        }
        // Thumb-32 integer ISA completion (Phase R-4): families the decoder
        // now implements (and executes; cpu/cortex-m/tests/fixtures/cpu_spec_pending +
        // tests/thumb32_int.rs + tests/int_isa_e2e.rs) but that have no
        // isa_spec entry yet. Pinned per family so spec authoring moves an
        // exact count. The decoder enforces SBO/SBZ bits and refuses
        // UNPREDICTABLE register choices for these families, so every word
        // in these slices is a canonical encoding and a faithful spec can
        // retire the whole slice (no DecoderPermissive residue). RRX (DataProcReg), LDR.W PC (LoadStore*), CLREX and
        // the 32-bit hints classify as Narrowed* (an existing spec's mask
        // accepts them) and need no slice.
        DecodedInsn::ShiftRegW { .. }
        | DecodedInsn::ExtendW { .. }
        | DecodedInsn::ReverseW { .. } => {
            Some("t32-int: reg shift / extend / REV.W, decode-only, spec pending (R-4)")
        }
        DecodedInsn::MulW { .. } | DecodedInsn::LongMul { .. } => {
            Some("t32-int: MUL/MLA/MLS + long multiply, decode-only, spec pending (R-4)")
        }
        DecodedInsn::LdmW { .. } | DecodedInsn::StmW { .. } => {
            Some("t32-int: LDM/STM.W incl. PUSH.W/POP.W, decode-only, spec pending (R-4)")
        }
        DecodedInsn::LoadStoreDual { .. } | DecodedInsn::LdrdLiteral { .. } => {
            Some("t32-int: LDRD/STRD imm + LDRD literal, decode-only, spec pending (R-4)")
        }
        DecodedInsn::LoadExclusive { .. }
        | DecodedInsn::StoreExclusive { .. }
        | DecodedInsn::LoadAcquire { .. }
        | DecodedInsn::StoreRelease { .. } => {
            Some("t32-int: exclusives + acquire/release, decode-only, spec pending (R-4)")
        }
        DecodedInsn::TableBranch { .. } | DecodedInsn::Tt { .. } => {
            Some("t32-int: TBB/TBH + TT, decode-only, spec pending (R-4)")
        }
        // Only SG (E97F E97F) reaches here as structural; the F3AF hints
        // classify as NarrowedImmediate via B<cond>.W's loose mask.
        DecodedInsn::Sg => Some("t32-int: SG, decode-only, spec pending (R-4)"),
        DecodedInsn::Ssat { .. } | DecodedInsn::Usat { .. } => {
            Some("t32-int: SSAT/USAT, decode-only, spec pending (R-4)")
        }
        // DSP extension (Phase R-4, `cpu::dsp`): decoded and executed
        // (cpu/cortex-m/tests/dsp_isa.rs proptests against an ARM ARM pseudocode model,
        // cpu/cortex-m/tests/fixtures/cpu_spec_pending/dsp_32.toml, tests/dsp_e2e.rs)
        // but no isa_spec yet. Same guarantees as the t32-int slices: SP/PC
        // operands, Ra = SP, RdLo == RdHi, SMMLS Ra = PC, unallocated rows
        // and SBZ violations are `Undefined`, so every word here is a
        // canonical encoding (14 = R0-R12 + LR choices per register):
        //   parallel      36 ops x 14^3                          =  98,784
        //   Q-arith       4 x 14^3 + SSAT16/USAT16 2 x 16 x 14^2 =  17,248
        //   SEL/USAD8     14^3 + 14^3 + USADA8 14^4              =  43,904
        //   PKH / XTB16   2 x 32 x 14^3 + 2 x 4 x 15 x 14^2       = 199,136
        //   half/word mul (4 + 2) x 15 x 14^3 + SMLALxy 4 x 14 x 13 x 14^2
        //                                                        = 389,648
        //   dual mul      2 x 2 x 15 x 14^3 + 2 x 2 x 14 x 13 x 14^2
        //                                                        = 307,328
        //   SMMUL family  2 x 15 x 14^3 + SMMLS 2 x 14 x 14^3    = 159,152
        DecodedInsn::Dsp(dsp) => Some(match dsp {
            DspInsn::Parallel { .. } => {
                "dsp: parallel add/subtract, decode-only, spec pending (R-4)"
            }
            DspInsn::SatArith { .. } | DspInsn::Sat16 { .. } => {
                "dsp: QADD/QSUB/QDADD/QDSUB + SSAT16/USAT16, decode-only, spec pending (R-4)"
            }
            DspInsn::Sel { .. } | DspInsn::Usad8 { .. } => {
                "dsp: SEL / USAD8 / USADA8, decode-only, spec pending (R-4)"
            }
            DspInsn::Pkh { .. } | DspInsn::Extend16 { .. } => {
                "dsp: PKHBT/PKHTB + SXT(A)B16/UXT(A)B16, decode-only, spec pending (R-4)"
            }
            DspInsn::MulHalf { .. } | DspInsn::MulWord { .. } | DspInsn::MulHalfLong { .. } => {
                "dsp: SMUL/SMLA<x><y>, SMULW/SMLAW<y>, SMLAL<x><y>, decode-only, spec pending (R-4)"
            }
            DspInsn::DualMul { .. } | DspInsn::DualMulLong { .. } => {
                "dsp: SMUAD/SMUSD/SMLAD/SMLSD/SMLALD/SMLSLD, decode-only, spec pending (R-4)"
            }
            DspInsn::MostSigMul { .. } => {
                "dsp: SMMUL/SMMLA/SMMLS{R}, decode-only, spec pending (R-4)"
            }
        }),
        DecodedInsn::VmovSingleReg { .. }
        | DecodedInsn::Vldr { .. }
        | DecodedInsn::Vstr { .. }
        | DecodedInsn::VaddF32 { .. }
        | DecodedInsn::VsubF32 { .. }
        | DecodedInsn::VmulF32 { .. }
        | DecodedInsn::VdivF32 { .. }
        | DecodedInsn::VmovImmF32 { .. }
        | DecodedInsn::Vmrs { .. }
        | DecodedInsn::Vmsr { .. }
        | DecodedInsn::VcmpF32 { .. }
        | DecodedInsn::VcvtF32ToInt { .. }
        | DecodedInsn::VcvtIntToF32 { .. }
        | DecodedInsn::VmovRegF32 { .. }
        | DecodedInsn::VabsF32 { .. }
        | DecodedInsn::VnegF32 { .. }
        | DecodedInsn::VsqrtF32 { .. }
        | DecodedInsn::VmlaF32 { .. }
        | DecodedInsn::VmlsF32 { .. }
        | DecodedInsn::VnmulF32 { .. }
        | DecodedInsn::VnmlaF32 { .. }
        | DecodedInsn::VnmlsF32 { .. }
        | DecodedInsn::VfmaF32 { .. }
        | DecodedInsn::VfmsF32 { .. }
        | DecodedInsn::VfnmaF32 { .. }
        | DecodedInsn::VfnmsF32 { .. }
        | DecodedInsn::Vldr64 { .. }
        | DecodedInsn::Vstr64 { .. }
        | DecodedInsn::Vlazy { .. }
        | DecodedInsn::Vldm { .. }
        | DecodedInsn::Vstm { .. }
        | DecodedInsn::Vmov2 { .. }
        | DecodedInsn::VcvtFixed { .. }
        | DecodedInsn::VcvtF32ToIntRm { .. }
        | DecodedInsn::VrintF32 { .. }
        | DecodedInsn::VcvtHalf { .. }
        | DecodedInsn::VselF32 { .. }
        | DecodedInsn::VmaxnmF32 { .. }
        | DecodedInsn::VminnmF32 { .. } => {
            Some("vfp: FPv5-SP single-precision decode, spec pending (FPU PoC)")
        }
        _ => None,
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

/// Phase S-6 (spec validator enhancement): every spec in the RP2350
/// match set must have a unique `name`. Catches copy-paste typos that
/// the matcher itself cannot see (encoding may differ but the
/// human-facing identity collides, making diagnostics ambiguous).
#[test]
fn all_spec_names_are_unique() {
    let entries = all_rp2350_specs();
    let specs: Vec<&mimop_testkit::isa_spec::InstructionSpec<CpuState>> =
        entries.iter().map(|e| e.spec).collect();
    let errors = mimop_testkit::isa_spec::spec_validator::validate_unique_spec_names(&specs);
    if errors.is_empty() {
        return;
    }
    eprintln!("Duplicate spec names found in RP2350 match set:");
    for e in &errors {
        eprintln!("  {} - {}", e.spec_name, e.message);
    }
    panic!("RP2350 spec set has {} duplicate name(s).", errors.len());
}

/// Phase S-4 (a) follow-up: every entry's embedded `mask_pattern` must
/// agree with `EncodingMaskPattern::from_encoding(&spec.encoding)`.
#[test]
fn all_entries_have_consistent_mask_pattern() {
    let entries = all_rp2350_specs();
    let errors =
        mimop_testkit::isa_spec::spec_validator::validate_match_entry_mask_pattern_consistency(
            &entries,
        );
    if errors.is_empty() {
        return;
    }
    eprintln!("RP2350 mask_pattern drift detected:");
    for e in &errors {
        eprintln!("  {} - {}", e.spec_name, e.message);
    }
    panic!("RP2350 has {} mask_pattern drift error(s).", errors.len());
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
        (InsnKind::Bx, 99, reg_rm),
        (InsnKind::Blx, 99, reg_rm),
        (InsnKind::Bxns, 16, reg_rm),
        (InsnKind::Blxns, 16, reg_rm),
        (InsnKind::Svc, 256, unimpl),
        (InsnKind::Bkpt, 256, unimpl),
        (InsnKind::It, 240, unimpl),
        // CPS decodes to 5 word patterns per InsnKind on RP2350. The
        // decoder matches bits [15:5] = 0b101_1011_0011 and then looks
        // at (IM, A:I:F) only — bit 3 of the halfword is *not*
        // constrained, so each canonical encoding has a bit-3=1
        // shadow. For Cpsie (IM=0):
        //   bit3=0: 0xB661 (`f`), 0xB663 (`if`)        [2 words]
        //   bit3=1: 0xB669 (`f`), 0xB66A (`i`), 0xB66B (`if`)  [3 words]
        // (0xB662, the canonical `i`, is matched by the imported spec
        // and so is excluded from the decoder-only gap.) Symmetric for
        // Cpsid with IM=1. The `a` bit (bit 2 set) and AIF=0 still
        // return Undefined, keeping those encodings out of this bucket.
        // The bit-3 lenience is a known decoder quirk (ARM ARM marks
        // bit 3 SBZ) tracked separately; tightening it would drop both
        // counts to 2. Until then the snapshot pins current behaviour.
        (InsnKind::Cpsie, 5, port),
        (InsnKind::Cpsid, 5, port),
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
