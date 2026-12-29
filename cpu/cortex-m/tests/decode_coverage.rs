//! Every instruction form of a core must decode, forms the core lacks must be
//! refused, and two forms must not decode to the same operation.
//!
//! The words come from the GNU assembler, so they do not share a
//! misreading of the manual with the decoder.

use mimop_core::bus::BusAccessor;
use mimop_cortex_m::mainline::cortex_m33::CortexM33CoprocFault;
use mimop_cortex_m::mainline::decode::{DecodedInsn, is_32bit_prefix};
use mimop_cortex_m::mainline::decode_cache::decode_for;
use mimop_cortex_m::mainline::execute::CpuError;
use mimop_cortex_m::mainline::profile::MainlineProfile;
use mimop_cortex_m::mainline::state::CpuState;
use mimop_cortex_m::mainline::{CortexM3, CortexM4F, CortexM7, FpExtension, MainlineArch};
use mimop_cortex_m::v6m;
use std::collections::{BTreeMap, HashMap};
use std::process::Command;

const FIXTURE: &str = include_str!("fixtures/decode/instructions.txt");

/// Assembler options that accept each group.
const GROUPS: &[(&str, &str, Option<&str>)] = &[
    ("v6m", "cortex-m0plus", None),
    ("v7m", "cortex-m3", None),
    ("dsp", "cortex-m4", None),
    ("fpv4_sp", "cortex-m4", Some("fpv4-sp-d16")),
    ("fpv5_sp", "cortex-m33", Some("fpv5-sp-d16")),
    ("fpv5_dp", "cortex-m7", Some("fpv5-d16")),
    ("v8m", "cortex-m33", Some("fpv5-sp-d16")),
];

/// UNPREDICTABLE, not UNDEFINED, on the cores without them, or accepted there
/// although the assembler refuses them (VMOV to a scalar with single precision).
const NOT_REFUSED_ELSEWHERE: &[&str] = &[
    "cpsid f",
    "cpsie f",
    "ssbb",
    "pssbb",
    "mrs r0, basepri",
    "msr basepri, r0",
    "msr basepri_max, r0",
    "mrs r0, faultmask",
    "msr apsr_nzcvqg, r0",
    "msr apsr_g, r0",
    "bxns lr",
    "blxns r0",
    "mrs r0, msplim",
    "msr psplim, r0",
    "mrs r0, msp_ns",
    "msr control_ns, r0",
    "vmov.32 d0[0], r0",
    "vmov.32 d0[1], r0",
    "vmov.32 r0, d0[0]",
    "vmov.32 r0, d0[1]",
];

/// Instructions the emulator does not execute yet; it halts on them.
const MISSING: &[(&str, &str)] = &[];

/// Forms that mean the same to an emulator without caches or speculation,
/// or are two names of one operation.
const EQUIVALENT: &[&[&str]] = &[
    &["dsb", "ssbb", "pssbb"],
    &["nop.w", "dbg #1", "csdb"],
    &[
        "pld [r0, #4]",
        "pld [r0, #-4]",
        "pld [r0, r1]",
        "pld [pc, #4]",
        "pli [r0, #4]",
        "pli [r0, r1]",
    ],
    &["ldc p0, c1, [r0]", "stc p0, c1, [r0]"],
    &["vmov s0, s1, r0, r1", "vmov d0, r0, r1"],
    &["vmov r0, r1, s0, s1", "vmov r0, r1, d0"],
    &["vmov s0, r0", "vmov.32 d0[0], r0"],
    &["vmov r0, s0", "vmov.32 r0, d0[0]"],
];

struct Form {
    group: &'static str,
    hw1: u16,
    hw2: Option<u16>,
    asm: &'static str,
}

fn forms() -> Vec<Form> {
    let mut group = "";
    let mut forms = Vec::new();
    for line in FIXTURE.lines() {
        if let Some(name) = line.strip_prefix('[') {
            group = name.trim_end_matches(']');
        } else if !line.is_empty() && !line.starts_with('#') {
            let (words, asm) = line.split_once("  ").expect("words, two spaces, assembly");
            let mut words = words
                .split(' ')
                .map(|w| u16::from_str_radix(w, 16).expect("hex halfword"));
            forms.push(Form {
                group,
                hw1: words.next().unwrap(),
                hw2: words.next(),
                asm,
            });
        }
    }
    forms
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Operation(String),
    Refused,
}

/// Without an FPU, CP10 and CP11 instructions raise NOCP.
fn mainline(insn: DecodedInsn, hw2: Option<u16>) -> Outcome {
    match insn {
        DecodedInsn::Undefined { .. } => Outcome::Refused,
        DecodedInsn::CoprocStub { .. } if hw2.is_some_and(|hw| hw & 0x0E00 == 0x0A00) => {
            Outcome::Refused
        }
        insn => Outcome::Operation(format!("{insn:?}")),
    }
}

/// The M33 of the RP2350 without its coprocessors. The `CortexM33` of the
/// crate has no Security extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct SecureM33;

impl MainlineProfile for SecureM33 {
    const SECURE: bool = true;
    const ARCH: MainlineArch = MainlineArch::V8MMainline;
    const FPU: FpExtension = FpExtension::FPv5Sp;
    type CoprocState = ();
    type CoprocFaultKind = CortexM33CoprocFault;
    type Ports<'a> = ();

    fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
        _: &mut CpuState<Self>,
        _: &mut B,
        _: &Ctx,
        _: &mut (),
        _: &DecodedInsn,
    ) -> Result<bool, CpuError<Self>> {
        unreachable!("the test only decodes")
    }
}

type Decode = fn(u16, Option<u16>) -> Outcome;

const CORES: &[(&str, Decode, &[&str])] = &[
    (
        "Cortex-M0+",
        |a, b| match v6m::decode::decode(a, b).unwrap() {
            v6m::decode::DecodedInsn::Undefined { .. } => Outcome::Refused,
            insn => Outcome::Operation(format!("{insn:?}")),
        },
        &["v6m"],
    ),
    (
        "Cortex-M3",
        |a, b| mainline(decode_for::<CortexM3>(a, b).unwrap(), b),
        &["v6m", "v7m"],
    ),
    (
        "Cortex-M4F",
        |a, b| mainline(decode_for::<CortexM4F>(a, b).unwrap(), b),
        &["v6m", "v7m", "dsp", "fpv4_sp"],
    ),
    (
        "Cortex-M7",
        |a, b| mainline(decode_for::<CortexM7>(a, b).unwrap(), b),
        &["v6m", "v7m", "dsp", "fpv4_sp", "fpv5_sp", "fpv5_dp"],
    ),
    (
        "Cortex-M33 (Secure)",
        |a, b| mainline(decode_for::<SecureM33>(a, b).unwrap(), b),
        &["v6m", "v7m", "dsp", "fpv4_sp", "fpv5_sp", "v8m"],
    ),
];

#[test]
fn cores_decode_their_instructions_and_refuse_the_others() {
    let mut wrong = Vec::new();
    for (core, decode, groups) in CORES {
        for form in forms() {
            let present = groups.contains(&form.group);
            if !present && NOT_REFUSED_ELSEWHERE.contains(&form.asm) {
                continue;
            }
            let outcome = decode(form.hw1, form.hw2);
            let decodes = present && !MISSING.contains(&(core, form.asm));
            if (outcome == Outcome::Refused) == decodes {
                wrong.push(format!("{core}: {} -> {outcome:?}", form.asm));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn different_instructions_decode_to_different_operations() {
    let mut wrong = Vec::new();
    for (core, decode, groups) in CORES {
        let mut seen: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for form in forms().iter().filter(|f| groups.contains(&f.group)) {
            if let Outcome::Operation(insn) = decode(form.hw1, form.hw2) {
                seen.entry(insn).or_default().push(form.asm);
            }
        }
        for (insn, asm) in seen {
            let known = EQUIVALENT
                .iter()
                .any(|set| asm.iter().all(|form| set.contains(form)));
            if asm.len() > 1 && !known {
                wrong.push(format!("{core}: {insn} <- {asm:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_fixture_matches_the_assembler() {
    const SLOT: usize = 16;
    if Command::new("arm-none-eabi-as")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skip: arm-none-eabi-as is not installed");
        return;
    }
    let dir = std::env::temp_dir().join(format!("mimop-decode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |cmd: &mut Command| {
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let mut by_group: HashMap<&str, Vec<Form>> = HashMap::new();
    for form in forms() {
        by_group.entry(form.group).or_default().push(form);
    }
    let mut wrong = Vec::new();
    for (group, cpu, fpu) in GROUPS {
        let forms = by_group.remove(group).expect("group has instructions");
        let mut source = format!(".syntax unified\n.cpu {cpu}\n.thumb\n");
        if let Some(fpu) = fpu {
            source += &format!(".fpu {fpu}\n");
        }
        for (i, form) in forms.iter().enumerate() {
            source += &format!(".org {}\n{}\n", i * SLOT, form.asm);
        }
        source += &format!(".org {}\n", forms.len() * SLOT);
        let (s, o, bin) = (dir.join("a.s"), dir.join("a.o"), dir.join("a.bin"));
        std::fs::write(&s, source).unwrap();
        run(Command::new("arm-none-eabi-as").arg(&s).arg("-o").arg(&o));
        run(Command::new("arm-none-eabi-objcopy")
            .args(["-O", "binary"])
            .args([&o, &bin]));
        let code = std::fs::read(&bin).unwrap();
        for (form, slot) in forms.iter().zip(code.chunks(SLOT)) {
            let hw = |i: usize| u16::from_le_bytes([slot[i], slot[i + 1]]);
            let hw2 = is_32bit_prefix(hw(0)).then(|| hw(2));
            if (form.hw1, form.hw2) != (hw(0), hw2) {
                let words = hw2.map_or(format!("{:04x}", hw(0)), |hw2| {
                    format!("{:04x} {hw2:04x}", hw(0))
                });
                wrong.push(format!("[{group}] {words}  {}", form.asm));
            }
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(by_group.is_empty(), "unknown groups in the fixture");
    assert!(
        wrong.is_empty(),
        "the assembler gives:\n{}",
        wrong.join("\n")
    );
}
