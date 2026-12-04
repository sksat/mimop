//! Phase R-4 coproc Step 3 (DCP steps A and B) — double-precision coprocessor
//! end to end on the full `Rp2350System`.
//!
//! * the SDK encoding table in `cpu::dcp` against `arm-none-eabi-as` on the
//!   vendored pico-sdk `dcp_instr.inc.S` (skipped without the toolchain);
//! * `dcp_ops.s`: the pico-sdk canned macros and the `double_aeabi_dcp.S`
//!   wrappers (`__aeabi_dadd` / `dsub` / `drsub`, `__aeabi_dcmp*`,
//!   `__aeabi_cd{r}cmple` / `cdcmpeq`, `dclassify`) including their
//!   engaged-flag save/restore, run over a table of operand pairs and
//!   compared with the independent oracle; the firmware also pre-empts
//!   in-flight dsub / dcmp sequences with a saving-wrapper call after every
//!   instruction (built at test time, skipped without the toolchain);
//! * `dcp_ops_b.s` (DCP step B): `__aeabi_dmul` and the conversion /
//!   single-precision wrappers of `double_aeabi_dcp.S` / `float_aeabi_dcp.S`
//!   plus inline `dcp_dmul_m` / `dcp_fxprod_m`, with dmul pre-empted after
//!   each of its DCP instructions and d2iz / fmul / i2d pre-empted mid-way,
//!   against the oracle (built at test time, skipped without the toolchain);
//! * per-core DCP instances (always run).

mod dcp_oracle;

use std::cmp::Ordering;
use std::path::PathBuf;
use std::process::Command;

use essiun_rp2350::cpu::CpuState;
use essiun_rp2350::cpu::dcp::{DcpState, SDK_ENCODINGS};
use essiun_rp2350::system::{CpuCore, Rp2350System};

const IN_BASE: u32 = 0x2000_8000;
const OUT_BASE: u32 = 0x2001_8000;
/// Output record per pair (words): 0-1 `__aeabi_dadd(a, b)`, 2-3
/// `__aeabi_dsub`, 4-5 `__aeabi_drsub` (b - a), 6-7 inline `dcp_dadd_m`,
/// 8-13 `__aeabi_dcmp{eq,lt,le,ge,gt,un}`, 14 / 15 / 17 APSR after
/// `__aeabi_cdcmple` / `__aeabi_cdrcmple` / `__aeabi_cdcmpeq`, 16 APSR after
/// `dclassify(a)`, 18-27 a - b pre-empted after instruction k = 1..5 by a
/// saving `__aeabi_dadd(b, a)` call, 28-29 that inner result, 30 APSR after a
/// final `PCMP apsr_nzcv`, 31 RCMP of dcmp(a, b) pre-empted after ADD0.
const RECORD_WORDS: usize = 32;
const DONE: u32 = 0x600D_600D;

fn core(sys: &mut Rp2350System, n: usize) -> &mut CpuState {
    let slot = if n == 0 {
        &mut sys.core0
    } else {
        &mut sys.core1
    };
    let CpuCore::Arm(state) = slot else {
        unreachable!("core{n} is ARM")
    };
    state
}

fn firmware_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/firmware")
}

fn has_tool(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

// ----- encodings -----------------------------------------------------

#[test]
fn sdk_macro_encodings_match_the_assembler() {
    if !has_tool("arm-none-eabi-as") || !has_tool("arm-none-eabi-objcopy") {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    }
    const CDP: &[&str] = &[
        "INIT", "ADD0", "ADD1", "SUB1", "SQR0", "NORM", "NRDF", "NRDD", "NTDC", "NRDC",
    ];
    let mut src = String::from(
        ".syntax unified\n.cpu cortex-m33\n.thumb\n.include \"pico_sdk_dcp/dcp_instr.inc.S\"\n",
    );
    for &(name, hw1, _) in SDK_ENCODINGS {
        let args = if CDP.contains(&name) {
            ""
        } else if hw1 & 0xEFF0 == 0xEE10 {
            " r3" // MRC / MRC2
        } else if ["RXMS", "RYMS", "PXMS", "PYMS"].contains(&name) {
            " r1,r2,3" // RXMS / RYMS / PXMS / PYMS
        } else {
            " r1,r2"
        };
        src += &format!("{name}{args}\n");
    }
    let dir = std::env::temp_dir().join(format!("essiun-dcp-enc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (s, o, bin) = (dir.join("t.S"), dir.join("t.o"), dir.join("t.bin"));
    std::fs::write(&s, src).unwrap();
    let ok = Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m33", "-mthumb", "-I"])
        .arg(firmware_dir())
        .arg(&s)
        .arg("-o")
        .arg(&o)
        .status()
        .unwrap()
        .success();
    assert!(ok, "assembling the vendored SDK macros failed");
    let ok = Command::new("arm-none-eabi-objcopy")
        .args(["-O", "binary", "-j", ".text"])
        .arg(&o)
        .arg(&bin)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let bytes = std::fs::read(&bin).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let hws: Vec<u16> = bytes
        .chunks(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    assert_eq!(hws.len(), 2 * SDK_ENCODINGS.len());
    for (i, &(name, hw1, hw2)) in SDK_ENCODINGS.iter().enumerate() {
        assert_eq!(
            (hws[2 * i], hws[2 * i + 1]),
            (hw1, hw2),
            "{name}: as {:04X} {:04X}",
            hws[2 * i],
            hws[2 * i + 1]
        );
    }
}

// ----- per-core instances ----------------------------------------------

#[test]
fn each_core_owns_its_dcp_instances() {
    // mcrr p4, #1, r3, r3, c0 (WXUP r3,r3) ; b .   (arm-none-eabi-as)
    let mut sys = Rp2350System::new();
    sys.scs0.write(0xD88, 0b11 << 8);
    let code: Vec<u8> = [0xEC43u16, 0x3410, 0xE7FE]
        .iter()
        .flat_map(|hw| hw.to_le_bytes())
        .collect();
    sys.bus.sram_mut().load(0x2000_0000, &code);
    let c0 = core(&mut sys, 0);
    c0.reg.pc = 0x2000_0000;
    c0.reg.sp_main = 0x2008_0000;
    c0.reg.r[3] = 0x3FF0_0000; // 1.0 = 0x3FF00000_3FF00000 → normal
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    let d = core(&mut sys, 0).coproc.dcp;
    assert_eq!(d[0].xe, 0x3FF);
    assert!(d[0].engaged());
    assert_eq!(d[1], DcpState::default(), "CP5 instance untouched");
    assert_eq!(
        core(&mut sys, 1).coproc.dcp,
        [DcpState::default(); 2],
        "core 1 has its own DCPs"
    );
}

// ----- firmware ----------------------------------------------------------

/// Deterministic extra operand pairs: xorshift-driven, biased like the
/// numeric proptest (near-tie exponent gaps, ±k-ulp cancellation).
fn extra_pairs(n: usize) -> Vec<(u64, u64)> {
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    (0..n)
        .map(|i| {
            let a = next();
            let b = match i % 3 {
                0 => next(),
                1 => {
                    let e = ((a >> 52) & 0x7FF).saturating_sub(next() % 70);
                    (next() & (1 << 63 | ((1 << 52) - 1))) | e << 52
                }
                _ => (a as i64).wrapping_add((next() % 9) as i64 - 4) as u64 ^ (next() & 1 << 63),
            };
            (a, b)
        })
        .collect()
}

fn nzcv(apsr: u32) -> u32 {
    apsr >> 28
}

/// The SDK `generic_save_state` / `generic_restore_state` excerpt in
/// `dcp_ops.s` is verbatim again (STRD + POP.W, no LDR/STR replacement
/// sequences), so the oracle run below exercises the SDK's own state
/// save/restore instructions.
#[test]
fn dcp_firmware_uses_the_sdk_verbatim_save_restore() {
    let src = std::fs::read_to_string(firmware_dir().join("dcp_ops.s")).unwrap();
    for line in [
        "  strd r0, r1, [sp, #8 + 0]",
        "  strd r0, r1, [sp, #8 + 8]",
        "  strd r0, r1, [sp, #8 + 16]",
        "  pop {r12, r14}\n  WXMD r12, r14\n  pop {r12, r14}\n  WYMD r12, r14\n  pop {r12, r14}\n  WEFD r12, r14\n  pop {pc}",
    ] {
        assert!(src.contains(line), "dcp_ops.s lacks SDK sequence {line:?}");
    }
    assert!(
        !src.contains("@ essiun:"),
        "dcp_ops.s still carries an `essiun:` replacement inside the SDK excerpt"
    );
    let Some(elf) = essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "dcp_ops")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "ELF check: arm-none-eabi toolchain not available",
        );
        return;
    };
    // strd r0, r1, [sp, #8] = E9CD 0102; pop.w {r12, r14} = E8BD 5000.
    for (what, bytes) in [
        ("STRD", [0xCD, 0xE9, 0x02, 0x01]),
        ("POP.W {r12, r14}", [0xBD, 0xE8, 0x00, 0x50]),
    ] {
        assert!(
            elf.windows(4).any(|w| w == bytes),
            "{what} not assembled into dcp_ops"
        );
    }
}

#[test]
fn dcp_firmware_matches_the_oracle() {
    let Some(elf) = essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "dcp_ops")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let s = dcp_oracle::specials();
    let mut pairs: Vec<(u64, u64)> = s
        .iter()
        .flat_map(|&a| s.iter().map(move |&b| (a, b)))
        .collect();
    pairs.extend(extra_pairs(1000));

    // The record area holds ~2,800 pairs, so run the firmware on fresh
    // systems in chunks and concatenate the records.
    let mut out = Vec::with_capacity(4 * RECORD_WORDS * pairs.len());
    let mut steps = 0u64;
    for chunk in pairs.chunks(CHUNK_PAIRS) {
        steps += run_chunk(&elf, chunk, &mut out);
    }

    let word = |rec: usize, w: usize| {
        let o = 4 * (RECORD_WORDS * rec + w);
        u32::from_le_bytes(out[o..o + 4].try_into().unwrap())
    };
    let dword = |rec: usize, w: usize| (word(rec, w + 1) as u64) << 32 | word(rec, w) as u64;

    for (i, &(a, b)) in pairs.iter().enumerate() {
        let ctx = format!("pair {i}: a={a:#018x} b={b:#018x}");
        let sum = dcp_oracle::add(a, b, false);
        let diff = dcp_oracle::add(a, b, true);
        assert_eq!(dword(i, 0), sum, "__aeabi_dadd {ctx}");
        assert_eq!(dword(i, 2), diff, "__aeabi_dsub {ctx}");
        assert_eq!(
            dword(i, 4),
            dcp_oracle::add(b, a, true),
            "__aeabi_drsub {ctx}"
        );
        assert_eq!(dword(i, 6), sum, "dcp_dadd_m {ctx}");

        let ord = dcp_oracle::cmp(a, b);
        let lt = ord == Some(Ordering::Less);
        let eq = ord == Some(Ordering::Equal);
        let gt = ord == Some(Ordering::Greater);
        let expect = [eq, lt, lt || eq, gt || eq, gt, ord.is_none()];
        for (k, name) in ["eq", "lt", "le", "ge", "gt", "un"].iter().enumerate() {
            assert_eq!(word(i, 8 + k), expect[k] as u32, "__aeabi_dcmp{name} {ctx}");
        }
        // AEABI flag-returning comparisons: Z iff equal, C clear iff less
        // (unordered: C set, Z clear).
        let flags = |o: Option<Ordering>| match o {
            None => (false, true),
            Some(o) => (o == Ordering::Equal, o != Ordering::Less),
        };
        let zc = |apsr: u32| (apsr & 1 << 30 != 0, apsr & 1 << 29 != 0);
        assert_eq!(zc(word(i, 14)), flags(ord), "__aeabi_cdcmple {ctx}");
        assert_eq!(
            zc(word(i, 15)),
            flags(dcp_oracle::cmp(b, a)),
            "__aeabi_cdrcmple {ctx}"
        );
        assert_eq!(zc(word(i, 17)), flags(ord), "__aeabi_cdcmpeq {ctx}");
        assert_eq!(
            nzcv(word(i, 16)),
            dcp_oracle::classify(a),
            "dclassify {ctx}"
        );

        for k in 0..5 {
            assert_eq!(
                dword(i, 18 + 2 * k),
                diff,
                "dsub pre-empted after {} instructions {ctx}",
                k + 1
            );
        }
        assert_eq!(
            dword(i, 28),
            dcp_oracle::add(b, a, false),
            "inner dadd {ctx}"
        );
        assert_eq!(nzcv(word(i, 30)) & 0b1000, 0, "engaged after the run {ctx}");
        let rcmp = match ord {
            None => 0b1001,
            Some(Ordering::Less) => 0b1000,
            Some(Ordering::Equal) => 0b1110,
            Some(Ordering::Greater) => 0b1010,
        };
        assert_eq!(word(i, 31), rcmp << 28, "dcmp pre-empted after ADD0 {ctx}");
    }
    eprintln!("{} pairs, {steps} steps", pairs.len());
}

/// Pairs per firmware run (the record area between OUT_BASE and the stack
/// holds a little over 2,800).
const CHUNK_PAIRS: usize = 2048;

/// Run `dcp_ops` over `pairs` on a fresh system, append the records to
/// `out`; returns the step count.
fn run_chunk(elf: &[u8], pairs: &[(u64, u64)], out: &mut Vec<u8>) -> u64 {
    // Code < IN_BASE < inputs < OUT_BASE < records < stack (top 0x2008_0000).
    assert!(IN_BASE + 16 + 16 * pairs.len() as u32 <= OUT_BASE);
    assert!(OUT_BASE + (4 * RECORD_WORDS * pairs.len()) as u32 <= 0x2007_0000);
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).expect("ELF load");
    let mut input = Vec::with_capacity(16 + 16 * pairs.len());
    input.extend_from_slice(&(pairs.len() as u32).to_le_bytes());
    input.resize(16, 0);
    for &(a, b) in pairs {
        input.extend_from_slice(&a.to_le_bytes());
        input.extend_from_slice(&b.to_le_bytes());
    }
    sys.bus.sram_mut().load(IN_BASE, &input);

    let mut steps = 0u64;
    while core(&mut sys, 0).reg.r[11] != DONE {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        steps += 1;
        assert!(steps < 20_000_000, "firmware did not finish");
    }
    for i in 0..(4 * RECORD_WORDS * pairs.len()) as u32 {
        out.push(sys.bus.sram_mut().read8(OUT_BASE + i).unwrap());
    }
    assert!(!core(&mut sys, 0).coproc.dcp[0].engaged());
    steps
}

// ----- step B firmware ----------------------------------------------------

/// `dcp_ops_b` input record: a, b (doubles), fa, fb (floats), ia (int).
#[derive(Clone, Copy, Debug)]
struct RecB {
    a: u64,
    b: u64,
    fa: u32,
    fb: u32,
    ia: u32,
}

const IN_B: usize = 32;
const OUT_B_WORDS: usize = 64;
const CHUNK_B: usize = 1024;

/// Special-table records (every double special against eight partners,
/// float / int specials cycled alongside) plus xorshift-driven extras.
fn records_b() -> Vec<RecB> {
    let d = dcp_oracle::specials_b();
    let f = dcp_oracle::specials_f32();
    let n = dcp_oracle::specials_int();
    let mut recs = Vec::new();
    let mut k = 0usize;
    for (i, &a) in d.iter().enumerate() {
        for j in 0..8 {
            let b = d[(i * 7 + j * 13) % d.len()];
            recs.push(RecB {
                a,
                b,
                fa: f[k % f.len()],
                fb: f[(k * 5 + 3) % f.len()],
                ia: n[k % n.len()],
            });
            k += 1;
        }
    }
    for (i, (a, b)) in extra_pairs(600).into_iter().enumerate() {
        recs.push(RecB {
            a,
            b,
            fa: (a >> 32) as u32,
            fb: if i % 2 == 0 {
                (b >> 32) as u32
            } else {
                b as u32
            },
            ia: a as u32 ^ (b >> 17) as u32,
        });
    }
    recs
}

fn run_chunk_b(elf: &[u8], recs: &[RecB], out: &mut Vec<u32>) -> u64 {
    assert!(IN_BASE as usize + 16 + IN_B * recs.len() <= OUT_BASE as usize);
    assert!(OUT_BASE as usize + 4 * OUT_B_WORDS * recs.len() <= 0x2007_0000);
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).expect("ELF load");
    let mut input = Vec::with_capacity(16 + IN_B * recs.len());
    input.extend_from_slice(&(recs.len() as u32).to_le_bytes());
    input.resize(16, 0);
    for r in recs {
        input.extend_from_slice(&r.a.to_le_bytes());
        input.extend_from_slice(&r.b.to_le_bytes());
        input.extend_from_slice(&r.fa.to_le_bytes());
        input.extend_from_slice(&r.fb.to_le_bytes());
        input.extend_from_slice(&r.ia.to_le_bytes());
        input.extend_from_slice(&0u32.to_le_bytes());
    }
    sys.bus.sram_mut().load(IN_BASE, &input);
    let mut steps = 0u64;
    while core(&mut sys, 0).reg.r[11] != DONE {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        steps += 1;
        assert!(steps < 40_000_000, "firmware did not finish");
    }
    for i in 0..(4 * OUT_B_WORDS * recs.len()) as u32 {
        let byte = sys.bus.sram_mut().read8(OUT_BASE + i).unwrap() as u32;
        if i % 4 == 0 {
            out.push(byte);
        } else {
            *out.last_mut().unwrap() |= byte << (8 * (i % 4));
        }
    }
    assert!(!core(&mut sys, 0).coproc.dcp[0].engaged());
    steps
}

/// Step B on the full system: `__aeabi_dmul` + inline `dcp_dmul_m`, dmul
/// pre-empted after each of its seven DCP instructions, the int / uint /
/// float / double conversion wrappers (truncating, `double2int` towards
/// -Inf, `_r` rounding), `__aeabi_f{add,sub,rsub,mul}`, `float2int`,
/// `__aeabi_cfcmple` / `fcmplt`, `fclassify`, inline `dcp_fxprod_m`, and
/// d2iz / fmul / i2d sequences pre-empted mid-way — all against the oracle.
#[test]
fn dcp_step_b_firmware_matches_the_oracle() {
    use dcp_oracle as o;
    let Some(elf) =
        essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "dcp_ops_b")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let recs = records_b();
    let mut out = Vec::with_capacity(OUT_B_WORDS * recs.len());
    let mut steps = 0;
    for chunk in recs.chunks(CHUNK_B) {
        steps += run_chunk_b(&elf, chunk, &mut out);
    }
    for (i, r) in recs.iter().enumerate() {
        let w = |k: usize| out[OUT_B_WORDS * i + k];
        let dw = |k: usize| (w(k + 1) as u64) << 32 | w(k) as u64;
        let ctx = format!("record {i}: {r:x?}");
        let prod = o::mul(r.a, r.b);
        assert_eq!(dw(0), prod, "__aeabi_dmul {ctx}");
        assert_eq!(dw(2), prod, "dcp_dmul_m {ctx}");
        for k in 0..7 {
            assert_eq!(dw(4 + 2 * k), prod, "dmul pre-empted after {} {ctx}", k + 1);
        }
        assert_eq!(dw(18), o::mul(r.b, r.a), "inner dmul {ctx}");
        assert_eq!(dw(20), o::i2d(r.ia as i32), "__aeabi_i2d {ctx}");
        assert_eq!(dw(22), o::u2d(r.ia), "__aeabi_ui2d {ctx}");
        let (t, tu) = o::d2int(r.a, false);
        assert_eq!(w(24) as i32, t, "__aeabi_d2iz {ctx}");
        assert_eq!(w(25), tu, "__aeabi_d2uiz {ctx}");
        assert_eq!(w(26) as i32, o::d2int_floor(r.a), "double2int {ctx}");
        let (n, nu) = o::d2int(r.a, true);
        assert_eq!(w(27) as i32, n, "double2int_r {ctx}");
        assert_eq!(w(28), nu, "double2uint_r {ctx}");
        assert_eq!(w(29), o::d2f(r.a), "__aeabi_d2f {ctx}");
        assert_eq!(dw(30), o::f2d(r.fa), "__aeabi_f2d {ctx}");
        assert_eq!(w(32), o::fadd(r.fa, r.fb, false), "__aeabi_fadd {ctx}");
        assert_eq!(w(33), o::fadd(r.fa, r.fb, true), "__aeabi_fsub {ctx}");
        assert_eq!(w(34), o::fadd(r.fb, r.fa, true), "__aeabi_frsub {ctx}");
        let fprod = o::fmul(r.fa, r.fb);
        assert_eq!(w(35), fprod, "__aeabi_fmul {ctx}");
        assert_eq!(w(36), o::i2f(r.ia as i32), "__aeabi_i2f {ctx}");
        assert_eq!(w(37), o::u2f(r.ia), "__aeabi_ui2f {ctx}");
        let (ft, ftu) = o::f2int(r.fa, false);
        assert_eq!(w(38) as i32, ft, "__aeabi_f2iz {ctx}");
        assert_eq!(w(39), ftu, "__aeabi_f2uiz {ctx}");
        assert_eq!(w(40) as i32, o::f2int_floor(r.fa), "float2int {ctx}");
        let ord = o::fcmp(r.fa, r.fb);
        let zc = |apsr: u32| (apsr & 1 << 30 != 0, apsr & 1 << 29 != 0);
        let flags = match ord {
            None => (false, true),
            Some(x) => (x == Ordering::Equal, x != Ordering::Less),
        };
        assert_eq!(zc(w(41)), flags, "__aeabi_cfcmple {ctx}");
        assert_eq!(
            w(42),
            (ord == Some(Ordering::Less)) as u32,
            "__aeabi_fcmplt {ctx}"
        );
        assert_eq!(nzcv(w(43)), o::fclassify(r.fa), "fclassify {ctx}");
        assert_eq!(w(44) as i32, t, "d2iz pre-empted {ctx}");
        assert_eq!(w(45), fprod, "fmul pre-empted after RXYH {ctx}");
        assert_eq!(w(46), fprod, "fmul pre-empted after WXFM {ctx}");
        assert_eq!(dw(47), o::i2d(r.ia as i32), "i2d pre-empted {ctx}");
        assert_eq!(
            dw(49),
            o::mul(o::f2d(r.fa), o::f2d(r.fb)),
            "dcp_fxprod_m {ctx}"
        );
        assert_eq!(w(51), o::fadd(r.fb, r.fa, false), "inner fadd {ctx}");
        assert_eq!(nzcv(w(52)) & 0b1000, 0, "engaged after the run {ctx}");
    }
    eprintln!("{} records, {steps} steps", recs.len());
}
