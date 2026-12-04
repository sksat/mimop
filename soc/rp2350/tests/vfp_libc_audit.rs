//! Toolchain-gated regression for the FPv5-SP-D16 decode audit: every
//! 32-bit FP instruction (objdump mnemonic `v*` / `fldm*` / `fstm*`) in the
//! hard-float Cortex-M33 multilib `libc.a`, `libm.a` and `libgcc.a` must
//! decode to an implemented VFP variant — never `Undefined` or the silent
//! `CoprocStub` (no CP10/CP11 word decodes to the stub any more; VLSTM /
//! VLLDM are UNDEFINED without the Security Extension. The hard-float
//! multilib does not contain them; the soft-float libgcc's
//! `__gnu_cmse_nonsecure_call` does, and `libc_decode_audit.rs` allows
//! exactly those there).
//!
//! `libc_decode_audit.rs` guards the same libraries word-by-word regardless
//! of mnemonic (every `Undefined` / `CoprocStub` outside a documented
//! allowlist fails); this audit adds libm and the per-mnemonic report.
//!
//! The one exception is [`D16_TO_D31`]: libgcc's unwinder carries
//! `__gnu_Unwind_{Save,Restore}_VFP_D_16_to_31` for VFPv3-D32 frames. D16-
//! D31 do not exist on FPv5-SP-D16, so those words are architecturally
//! UNDEFINED (and unreachable: no frame on this target describes them).
//!
//! Skips when `arm-none-eabi-gcc` / `arm-none-eabi-objdump` are missing.

use std::collections::BTreeMap;
use std::process::Command;

use essiun_rp2350::cpu::decode::{DecodedInsn, InsnKind, decode};

/// `vldmia r0, {d16-d31}` / `vstmia r0, {d16-d31}` — must stay UNDEFINED.
const D16_TO_D31: [(u16, u16); 2] = [(0xECD0, 0x0B20), (0xECC0, 0x0B20)];

const MULTILIB: [&str; 4] = [
    "-mcpu=cortex-m33",
    "-mthumb",
    "-mfloat-abi=hard",
    "-mfpu=fpv5-sp-d16",
];

fn tool_output(cmd: &mut Command) -> Option<String> {
    let out = cmd.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn library(flag: &str) -> Option<String> {
    let path = tool_output(Command::new("arm-none-eabi-gcc").args(MULTILIB).arg(flag))?;
    let path = path.trim().to_string();
    // `-print-file-name` echoes the bare name when the file is not found.
    std::path::Path::new(&path).is_file().then_some(path)
}

/// Parse `  1c4:\tec90 0b21 \tfldmiax\tr0, {d0-d15}` style objdump lines
/// into (hw1, hw2, mnemonic).
fn fp_words(disasm: &str) -> Vec<(u16, u16, String)> {
    let mut words = Vec::new();
    for line in disasm.lines() {
        let mut cols = line.split('\t');
        let (Some(addr), Some(raw), Some(mnem)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        if !addr.trim_end().ends_with(':') {
            continue;
        }
        let mnem = mnem.trim().to_string();
        let is_fp = mnem.starts_with('v') || mnem.starts_with("fldm") || mnem.starts_with("fstm");
        let halves: Vec<&str> = raw.split_whitespace().collect();
        if !is_fp || halves.len() != 2 || halves.iter().any(|h| h.len() != 4) {
            continue;
        }
        let (Ok(hw1), Ok(hw2)) = (
            u16::from_str_radix(halves[0], 16),
            u16::from_str_radix(halves[1], 16),
        ) else {
            continue;
        };
        words.push((hw1, hw2, mnem));
    }
    words
}

#[test]
fn hardfp_libc_libm_libgcc_fp_words_all_decode() {
    let libs = [
        library("-print-file-name=libc.a"),
        library("-print-file-name=libm.a"),
        library("-print-libgcc-file-name"),
    ];
    if libs.iter().any(Option::is_none) {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi hard-float multilib unavailable",
        );
        return;
    }

    let mut total = 0usize;
    let mut unique = std::collections::BTreeSet::new();
    let mut bad: BTreeMap<String, (usize, u16, u16, InsnKind)> = BTreeMap::new();
    for lib in libs.iter().flatten() {
        let Some(disasm) = tool_output(Command::new("arm-none-eabi-objdump").arg("-d").arg(lib))
        else {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "arm-none-eabi-objdump unavailable",
            );
            return;
        };
        for (hw1, hw2, mnem) in fp_words(&disasm) {
            total += 1;
            if !unique.insert((hw1, hw2)) {
                continue;
            }
            let insn = decode(hw1, Some(hw2)).expect("32-bit prefix");
            if D16_TO_D31.contains(&(hw1, hw2)) {
                assert_eq!(insn.kind(), InsnKind::Undefined, "{hw1:04x} {hw2:04x}");
                continue;
            }
            if matches!(
                insn,
                DecodedInsn::Undefined { .. } | DecodedInsn::CoprocStub { .. }
            ) {
                let e = bad.entry(mnem).or_insert((0, hw1, hw2, insn.kind()));
                e.0 += 1;
            }
        }
    }
    println!(
        "FP audit: {total} FP words ({} unique) across libc/libm/libgcc",
        unique.len()
    );
    assert!(
        total > 1000,
        "suspiciously few FP words ({total}); parser broken?"
    );
    let report: Vec<String> = bad
        .iter()
        .map(|(m, (n, h1, h2, k))| format!("{m}: {n} unique words, e.g. {h1:04x} {h2:04x} → {k:?}"))
        .collect();
    assert!(
        report.is_empty(),
        "FP words that do not decode:\n{}",
        report.join("\n")
    );
}
