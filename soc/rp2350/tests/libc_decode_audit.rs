//! Toolchain-gated regression audit (Phase R-4 integer ISA completion):
//! disassemble the arm-none-eabi `libc.a` + `libgcc.a` multilibs that a
//! Cortex-M33 build links against and run every instruction word through
//! the RP2350 decoder. Any **integer** instruction (outside the
//! coprocessor/FP space, `(hw1 & 0xEC00) == 0xEC00`) that decodes as
//! `Undefined` fails the test — typical gcc-compiled C must not hit an
//! unimplemented integer encoding.
//!
//! Coprocessor/FP words that decode as `Undefined` or as the no-op
//! `CoprocStub` words are FP-side work tracked elsewhere; they are only
//! printed (run with `--nocapture`).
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

/// Mnemonic recorded for words objdump itself cannot disassemble
/// (`\t\t\t@ <UNDEFINED> instruction: ...`: e.g. the RP2350 DCP/RCP
/// coprocessor words in libgcc's `__aeabi_d*` helpers).
const OBJDUMP_UNDEFINED: &str = "<objdump-undefined>";

/// Parse `objdump -d` lines of the form `  2e:\te9dd 2100 \tldrd\t...`.
fn parse_words(text: &str) -> Vec<(u16, Option<u16>, String)> {
    let mut words = Vec::new();
    for line in text.lines() {
        let mut cols = line.split('\t');
        let (Some(addr), Some(hex)) = (cols.next(), cols.next()) else {
            continue;
        };
        // The mnemonic is the first non-empty column after the hex; for
        // words objdump cannot disassemble that column is an `@` comment.
        let Some(mnem) = cols.find(|c| !c.trim().is_empty()) else {
            continue;
        };
        if !addr.trim_end().ends_with(':') {
            continue;
        }
        let parts: Vec<&str> = hex.split_whitespace().collect();
        let parse = |s: &str| {
            (s.len() == 4)
                .then(|| u16::from_str_radix(s, 16).ok())
                .flatten()
        };
        let mnemonic = if mnem.trim_start().starts_with('@') {
            OBJDUMP_UNDEFINED.to_string()
        } else {
            mnem.split_whitespace().next().unwrap_or("").to_string()
        };
        if mnemonic.starts_with('.') {
            continue; // .word / .short literal data
        }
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
fn libc_and_libgcc_integer_words_all_decode() {
    let mut audited = 0usize;
    let mut skipped_grouping = 0usize;
    let mut failures: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut fp_notes: BTreeMap<String, usize> = BTreeMap::new();

    for (label, flags) in MULTILIBS {
        let (Some(libc), Some(libgcc)) = (
            gcc_print(flags, "-print-file-name=libc.a"),
            gcc_print(flags, "-print-libgcc-file-name"),
        ) else {
            eprintln!("skipping {label}: arm-none-eabi-gcc / multilib not available");
            continue;
        };
        let Ok(out) = Command::new("arm-none-eabi-objdump")
            .arg("-d")
            .arg(&libc)
            .arg(&libgcc)
            .output()
        else {
            eprintln!("skipping {label}: arm-none-eabi-objdump not available");
            continue;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let words = parse_words(&text);
        assert!(!words.is_empty(), "{label}: no instructions parsed");
        for (hw1, hw2, mnemonic) in words {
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
            let word = match hw2 {
                Some(hw2) => format!("{hw1:04x} {hw2:04x}"),
                None => format!("{hw1:04x}"),
            };
            match insn {
                // UDF is the permanently-undefined instruction (used by
                // abort paths); Undefined is its correct decode.
                DecodedInsn::Undefined { .. } if mnemonic == "udf" => {}
                DecodedInsn::Undefined { .. } if !coproc_space => {
                    let e = failures
                        .entry(format!("{label}: {mnemonic}"))
                        .or_insert((0, word));
                    e.0 += 1;
                }
                DecodedInsn::Undefined { .. } => {
                    *fp_notes.entry(format!("UNDEF {mnemonic}")).or_default() += 1;
                }
                DecodedInsn::CoprocStub { .. } => {
                    *fp_notes.entry(format!("STUB  {mnemonic}")).or_default() += 1;
                }
                _ => {}
            }
        }
    }

    if audited == 0 {
        eprintln!("skipping: arm-none-eabi toolchain not available");
        return;
    }
    println!(
        "audited {audited} instruction words \
         ({skipped_grouping} skipped: objdump grouping disagrees with the width rule)"
    );
    println!("coprocessor/FP space not executed faithfully (FP-side work):");
    for (k, n) in &fp_notes {
        println!("  {k} x{n}");
    }
    assert!(
        failures.is_empty(),
        "integer instructions decoding as Undefined:\n{}",
        failures
            .iter()
            .map(|(k, (n, w))| format!("  {k} x{n} (e.g. {w})"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
