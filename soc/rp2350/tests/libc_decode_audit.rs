//! Toolchain-gated regression audit (Phase R-4 integer ISA + FPv5-SP-D16
//! completeness): disassemble the arm-none-eabi `libc.a` + `libgcc.a`
//! multilibs that a Cortex-M33 build links against and run every
//! instruction word through the RP2350 decoder. The test fails on
//!
//! * any **integer** word (outside the coprocessor/FP space,
//!   `(hw1 & 0xEC00) == 0xEC00`) that decodes as `Undefined` (UDF aside) —
//!   typical gcc-compiled C must not hit an unimplemented integer encoding;
//! * any **coprocessor/FP** word that decodes as `Undefined`, except the
//!   documented [`is_d16_to_d31`] unwinder words and the Secure-only
//!   [`is_vlstm_vlldm`] words;
//! * any word that decodes as the silent no-op `CoprocStub`, except the
//!   documented [`is_iwmmxt_unwinder`] words;
//! * any disagreement between objdump's DSP-extension mnemonics
//!   ([`DSP_MNEMONICS`]) and the decoder's `Dsp` variant (both
//!   directions). The DSP words found are printed per mnemonic.
//!
//! The allowed words are printed (run with `--nocapture`). The FP half is
//! also guarded mnemonic-by-mnemonic (incl. libm) by `vfp_libc_audit.rs`.
//!
//! Skips gracefully when `arm-none-eabi-gcc` / `arm-none-eabi-objdump` are
//! not installed. Runtime is well under a second of objdump per multilib.

use essiun_rp2350::cpu::decode::{DecodedInsn, decode, is_32bit_prefix};
use std::collections::BTreeMap;
use std::process::Command;

/// (label, extra gcc flags selecting the multilib).
const MULTILIBS: &[(&str, &[&str])] = &[
    (
        "v8-m.main+fp/hard",
        &["-mfloat-abi=hard", "-mfpu=fpv5-sp-d16"],
    ),
    ("v8-m.main (soft-float)", &["-mfloat-abi=soft"]),
];

fn gcc_print(flags: &[&str], what: &str) -> Option<String> {
    let out = Command::new("arm-none-eabi-gcc")
        .args(["-mcpu=cortex-m33", "-mthumb"])
        .args(flags)
        .arg(what)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8(out.stdout).ok()?.trim().to_string();
    std::path::Path::new(&path).is_file().then_some(path)
}

/// `vldmia r0, {d16-d31}` / `vstmia r0, {d16-d31}` in libgcc's
/// `__gnu_Unwind_{Restore,Save}_VFP_D_16_to_31` (VFPv3-D32 frames). D16-D31
/// do not exist on FPv5-SP-D16, so these are architecturally UNDEFINED
/// (and unreachable: no frame on this target describes them).
fn is_d16_to_d31(hw1: u16, hw2: u16) -> bool {
    matches!((hw1, hw2), (0xECD0, 0x0B20) | (0xECC0, 0x0B20))
}

/// VLSTM / VLLDM (`1110 1100 001L Rn | 0000 1010 0000 0000`, exact
/// hw2): Secure lazy FP state save/restore in the soft-float libgcc's
/// `__gnu_cmse_nonsecure_call`. ARMv8-M makes them UNDEFINED outside
/// Secure state, and without a Security Extension model the core is never
/// Secure, so they decode as `Undefined`; the executor then halts on them
/// as an unmodelled instruction (`cpu::unmodelled`).
fn is_vlstm_vlldm(hw1: u16, hw2: u16) -> bool {
    hw1 & 0xFFE0 == 0xEC20 && hw2 == 0x0A00
}

/// iWMMXt LDC/STC{L,2} on coprocessor 1 (`wldrd`/`wstrd`/`wldrw`/`wstrw`,
/// base r0) in libgcc's `__gnu_Unwind_{Save,Restore}_WMMX{C,D}`. The
/// unwinder only reaches them for iWMMXt frames, which cannot exist on a
/// Cortex-M33, and RP2350 has no CP1. LDC/STC on non-FP coprocessors are
/// the residual stub's documented territory (a real M33 would raise
/// UNDEFINSTR / NOCP; KNOWN LIMITATION).
///
/// Exactly the unwinder's shapes: `ldcl/stcl p1, cr<n>, [r0], #8`
/// (`wldrd`/`wstrd wR0-wR15`, ECF0/ECE0 n102) and `ldc2/stc2 p1, cr<n>,
/// [r0], #4` for n = 8..11 (`wldrw`/`wstrw wCGR0-3`, FCB0/FCA0 n101).
fn is_iwmmxt_unwinder(hw1: u16, hw2: u16) -> bool {
    let crd = hw2 >> 12;
    match hw1 {
        0xECF0 | 0xECE0 => hw2 & 0x0FFF == 0x0102,
        0xFCB0 | 0xFCA0 => hw2 & 0x0FFF == 0x0101 && (8..=11).contains(&crd),
        _ => false,
    }
}

/// Mnemonic recorded for words objdump itself cannot disassemble
/// (`\t\t\t@ <UNDEFINED> instruction: ...`: e.g. the iWMMXt `wldrd` /
/// `wstrd` words in libgcc's unwinder, which objdump only decodes in
/// iWMMXt mode).
const OBJDUMP_UNDEFINED: &str = "<objdump-undefined>";

/// Parse `objdump -d` lines of the form `  2e:\te9dd 2100 \tldrd\t...`.
///
/// Every returned mnemonic is non-empty: a word objdump cannot disassemble
/// (the mnemonic column is an `@ <UNDEFINED> ...` comment, possibly after
/// extra empty tab columns) is recorded as [`OBJDUMP_UNDEFINED`].
fn parse_words(text: &str) -> Vec<(u16, Option<u16>, String)> {
    let mut words = Vec::new();
    for line in text.lines() {
        let mut cols = line.split('\t');
        let (Some(addr), Some(hex)) = (cols.next(), cols.next()) else {
            continue;
        };
        if !addr.trim_end().ends_with(':') {
            continue;
        }
        // The mnemonic is the first non-empty column after the hex; for
        // words objdump cannot disassemble that column is an `@` comment.
        let Some(mnem) = cols.map(str::trim).find(|c| !c.is_empty()) else {
            continue;
        };
        let mnemonic = if mnem.starts_with('@') {
            OBJDUMP_UNDEFINED.to_string()
        } else {
            match mnem.split_whitespace().next() {
                Some(m) => m.to_string(),
                None => continue,
            }
        };
        if mnemonic.starts_with('.') {
            continue; // .word / .short literal data
        }
        let parts: Vec<&str> = hex.split_whitespace().collect();
        let parse = |s: &str| {
            (s.len() == 4)
                .then(|| u16::from_str_radix(s, 16).ok())
                .flatten()
        };
        match parts.as_slice() {
            [a] => {
                if let Some(hw) = parse(a) {
                    words.push((hw, None, mnemonic));
                }
            }
            [a, b] => {
                if let (Some(hw1), Some(hw2)) = (parse(a), parse(b)) {
                    words.push((hw1, Some(hw2), mnemonic));
                }
            }
            _ => {}
        }
    }
    words
}

#[test]
fn parse_words_handles_every_objdump_line_shape() {
    let text = "\
00000000 <f>:\n\
   0:\tb510      \tpush\t{r4, lr}\n\
   2:\te9dd 2100 \tldrd\tr2, r1, [sp]\n\
  84:\tecf0 f102 \t\t\t@ <UNDEFINED> instruction: 0xecf0f102\n\
  88:\tee07 0fba \tmcr\t15, 0, r0, cr7, cr10, {5}\n\
  8c:\t00000000 \t.word\t0x00000000\n\
  90:\tbf00      \tnop\n\
  92:\tbf00      \t\n\
";
    let words = parse_words(text);
    assert_eq!(
        words,
        vec![
            (0xB510, None, "push".to_string()),
            (0xE9DD, Some(0x2100), "ldrd".to_string()),
            (0xECF0, Some(0xF102), OBJDUMP_UNDEFINED.to_string()),
            (0xEE07, Some(0x0FBA), "mcr".to_string()),
            (0xBF00, None, "nop".to_string()),
        ]
    );
}

#[test]
fn allowlist_predicates_match_only_the_documented_words() {
    // VLSTM sp / VLLDM sp (libgcc cmse) and the assembler's vlstm r0 / vlldm r1.
    for (hw1, hw2) in [
        (0xEC2D, 0x0A00),
        (0xEC3D, 0x0A00),
        (0xEC20, 0x0A00),
        (0xEC31, 0x0A00),
    ] {
        assert!(is_vlstm_vlldm(hw1, hw2), "{hw1:04x} {hw2:04x}");
        assert!(matches!(
            decode(hw1, Some(hw2)).unwrap(),
            DecodedInsn::Undefined { .. }
        ));
    }
    // iWMMXt unwinder words: ldcl/stcl p1 (objdump-undefined) and ldc2/stc2 p1.
    for (hw1, hw2) in [
        (0xECF0, 0xF102),
        (0xECE0, 0x0102),
        (0xFCB0, 0x8101),
        (0xFCA0, 0xB101),
    ] {
        assert!(is_iwmmxt_unwinder(hw1, hw2), "{hw1:04x} {hw2:04x}");
        assert!(matches!(
            decode(hw1, Some(hw2)).unwrap(),
            DecodedInsn::CoprocStub { .. }
        ));
    }
    // Not allowed: VLDM (P=0,U=1) on CP10, MCRR/MRRC p1, LDC on another CP /
    // another base register, a CP11 VLSTM-shaped word.
    for (hw1, hw2) in [
        (0xEC90, 0x0A04),
        (0xEC41, 0x0100),
        (0xEC51, 0x0100),
        (0xECF0, 0xF702),
        (0xECF1, 0xF102),
        (0xECF0, 0xF104), // other offset
        (0xECB0, 0xF102), // other P/U/D/W
        (0xFCB0, 0x7101), // wCGR range is cr8-cr11
        (0xFCB0, 0xC101),
    ] {
        assert!(!is_iwmmxt_unwinder(hw1, hw2), "{hw1:04x} {hw2:04x}");
    }
    assert!(!is_vlstm_vlldm(0xEC90, 0x0A04));
    assert!(!is_vlstm_vlldm(0xEC20, 0x0B00));
    for (hw1, hw2) in [(0xECD0, 0x0B20), (0xECC0, 0x0B20)] {
        assert!(is_d16_to_d31(hw1, hw2));
        assert!(matches!(
            decode(hw1, Some(hw2)).unwrap(),
            DecodedInsn::Undefined { .. }
        ));
    }
}

/// DSP-extension mnemonics as objdump prints them (an IT-block condition
/// suffix may follow). UMAAL, architecturally DSP, decodes with the long
/// multiplies (`LongMul`) and is not listed.
const DSP_MNEMONICS: &[&str] = &[
    "sadd16", "sasx", "ssax", "ssub16", "sadd8", "ssub8", "qadd16", "qasx", "qsax", "qsub16",
    "qadd8", "qsub8", "shadd16", "shasx", "shsax", "shsub16", "shadd8", "shsub8", "uadd16", "uasx",
    "usax", "usub16", "uadd8", "usub8", "uqadd16", "uqasx", "uqsax", "uqsub16", "uqadd8", "uqsub8",
    "uhadd16", "uhasx", "uhsax", "uhsub16", "uhadd8", "uhsub8", "qadd", "qsub", "qdadd", "qdsub",
    "ssat16", "usat16", "sel", "usad8", "usada8", "pkhbt", "pkhtb", "sxtb16", "sxtab16", "uxtb16",
    "uxtab16", "smulbb", "smulbt", "smultb", "smultt", "smlabb", "smlabt", "smlatb", "smlatt",
    "smulwb", "smulwt", "smlawb", "smlawt", "smlalbb", "smlalbt", "smlaltb", "smlaltt", "smuad",
    "smuadx", "smusd", "smusdx", "smlad", "smladx", "smlsd", "smlsdx", "smlald", "smlaldx",
    "smlsld", "smlsldx", "smmul", "smmulr", "smmla", "smmlar", "smmls", "smmlsr",
];

/// Condition suffixes objdump appends inside IT blocks.
const CONDS: &[&str] = &[
    "", "eq", "ne", "cs", "cc", "hs", "lo", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt",
    "le", "al",
];

fn is_dsp_mnemonic(m: &str) -> bool {
    DSP_MNEMONICS
        .iter()
        .any(|d| m.strip_prefix(d).is_some_and(|rest| CONDS.contains(&rest)))
}

#[test]
fn dsp_mnemonic_predicate_is_exact() {
    for m in [
        "qadd", "qaddeq", "smlaltt", "sel", "sxtb16", "uhsub8ne", "smmlsr",
    ] {
        assert!(is_dsp_mnemonic(m), "{m}");
    }
    // Base-ISA neighbours sharing a prefix are not DSP.
    for m in [
        "smull", "smlal", "umaal", "sxtb", "sxtb.w", "uxtab", "ssat", "usat", "mul", "qadd16x",
    ] {
        assert!(!is_dsp_mnemonic(m), "{m}");
    }
}

#[test]
fn libc_and_libgcc_words_all_decode() {
    let mut audited = 0usize;
    let mut skipped_grouping = 0usize;
    let mut failures: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut allowed: BTreeMap<String, usize> = BTreeMap::new();
    let mut dsp_words: BTreeMap<String, usize> = BTreeMap::new();

    for (label, flags) in MULTILIBS {
        let (Some(libc), Some(libgcc)) = (
            gcc_print(flags, "-print-file-name=libc.a"),
            gcc_print(flags, "-print-libgcc-file-name"),
        ) else {
            essiun_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{label}: arm-none-eabi-gcc / multilib not available"
            ));
            continue;
        };
        let Ok(out) = Command::new("arm-none-eabi-objdump")
            .arg("-d")
            .arg(&libc)
            .arg(&libgcc)
            .output()
        else {
            essiun_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{label}: arm-none-eabi-objdump not available"
            ));
            continue;
        };
        assert!(out.status.success(), "{label}: objdump failed");
        let text = String::from_utf8_lossy(&out.stdout);
        let words = parse_words(&text);
        assert!(!words.is_empty(), "{label}: no instructions parsed");
        for (hw1, hw2, mnemonic) in words {
            assert!(!mnemonic.is_empty(), "{label}: empty mnemonic parsed");
            if hw2.is_some() != is_32bit_prefix(hw1) {
                // objdump grouping disagrees with the Thumb width rule:
                // data in a code section, not an instruction. Counted and
                // reported so a growing number stays visible.
                skipped_grouping += 1;
                continue;
            }
            audited += 1;
            let insn = decode(hw1, hw2).expect("hw2 supplied for 32-bit prefixes");
            let coproc_space = hw2.is_some() && (hw1 & 0xEC00) == 0xEC00;
            let lo = hw2.unwrap_or(0);
            let word = match hw2 {
                Some(hw2) => format!("{hw1:04x} {hw2:04x}"),
                None => format!("{hw1:04x}"),
            };
            // DSP extension (R-4): objdump's DSP mnemonics and the
            // decoder's `Dsp` variant must agree in both directions.
            let is_dsp = matches!(insn, DecodedInsn::Dsp(_));
            if is_dsp {
                *dsp_words.entry(format!("{label}: {mnemonic}")).or_default() += 1;
            }
            if is_dsp != is_dsp_mnemonic(&mnemonic) {
                failures
                    .entry(format!(
                        "{label}: DSP-mismatch {mnemonic} decoded as {insn:?}"
                    ))
                    .or_insert((0, word.clone()))
                    .0 += 1;
            }
            let mut fail = |what: &str| {
                let e = failures
                    .entry(format!("{label}: {what} {mnemonic}"))
                    .or_insert((0, word.clone()));
                e.0 += 1;
            };
            match insn {
                // UDF is the permanently-undefined instruction (used by
                // abort paths); Undefined is its correct decode.
                DecodedInsn::Undefined { .. } if mnemonic == "udf" => {}
                DecodedInsn::Undefined { .. } if coproc_space && is_d16_to_d31(hw1, lo) => {
                    *allowed
                        .entry(format!("UNDEF {mnemonic} (D16-D31 unwinder)"))
                        .or_default() += 1;
                }
                DecodedInsn::Undefined { .. } if coproc_space && is_vlstm_vlldm(hw1, lo) => {
                    *allowed
                        .entry(format!("UNDEF {mnemonic} (Secure-only lazy FP)"))
                        .or_default() += 1;
                }
                DecodedInsn::Undefined { .. } => fail("UNDEF"),
                DecodedInsn::CoprocStub { .. } if is_iwmmxt_unwinder(hw1, lo) => {
                    *allowed
                        .entry(format!("STUB  {mnemonic} (iWMMXt unwinder)"))
                        .or_default() += 1;
                }
                DecodedInsn::CoprocStub { .. } => fail("STUB"),
                _ => {}
            }
        }
    }

    if audited == 0 {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    }
    println!(
        "audited {audited} instruction words \
         ({skipped_grouping} skipped: objdump grouping disagrees with the width rule)"
    );
    println!("DSP-extension words (decode as `Dsp`):");
    if dsp_words.is_empty() {
        println!("  (none: newlib / libgcc are built without DSP instructions)");
    }
    for (k, n) in &dsp_words {
        println!("  {k} x{n}");
    }
    println!("documented Undefined / CoprocStub words:");
    for (k, n) in &allowed {
        println!("  {k} x{n}");
    }
    assert!(
        failures.is_empty(),
        "words decoding as Undefined / silent CoprocStub, or DSP mismatches:\n{}",
        failures
            .iter()
            .map(|(k, (n, w))| format!("  {k} x{n} (e.g. {w})"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
