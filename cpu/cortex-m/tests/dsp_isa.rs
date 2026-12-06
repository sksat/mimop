//! DSP extension (Phase R-4): decode + execute of every Thumb-32 DSP
//! instruction the RP2350 Cortex-M33 implements, checked three ways:
//!
//! * the test-side encoders (written from the ARMv8-M ARM encoding
//!   diagrams) reproduce the `arm-none-eabi-as -mcpu=cortex-m33` words;
//! * proptests run each instruction on a `CpuState` and compare Rd / RdLo
//!   / RdHi, Q and GE against the independent pseudocode model in
//!   `support/dsp_ref.rs` (random registers incl. aliasing and LR, random
//!   operands biased towards lane / saturation edges, random incoming Q
//!   and GE so stickiness and preservation are covered);
//! * UNPREDICTABLE register choices, unallocated rows and SBO/SBZ
//!   violations decode as `Undefined`.
//!
//! Also covers MSR APSR_g / APSR_nzcvq / APSR_nzcvqg mask handling.
//! Flag / lane edge fixtures live in
//! `tests/fixtures/cpu_spec_pending/dsp_32.toml` (run by `cpu_exec.rs`).

#[path = "support/dsp_ref.rs"]
mod dsp_ref;

use dsp_ref::*;
use essiun_core::bus::MockBus;
use essiun_cortex_m::mainline::CortexM33;
use essiun_cortex_m::mainline::decode::{DecodedInsn, decode};
use essiun_cortex_m::mainline::execute::execute_one;
use essiun_cortex_m::mainline::state::{CpuState as GenericCpuState, Registers};
type CpuState = GenericCpuState<CortexM33>;
use proptest::prelude::*;

const BASE: u32 = 0x2000_0000;

// --- Encoders (ARMv8-M ARM encoding diagrams) ------------------------------

fn par_fields(mn: &str) -> (u16, u16, u16) {
    let (prefix, op) = ["uq", "uh", "sh", "q", "s", "u"]
        .iter()
        .find_map(|p| {
            mn.strip_prefix(p).and_then(|rest| {
                ["add16", "sub16", "asx", "sax", "add8", "sub8"]
                    .contains(&rest)
                    .then_some((*p, rest))
            })
        })
        .unwrap();
    let op1 = match op {
        "add8" => 0b000,
        "add16" => 0b001,
        "asx" => 0b010,
        "sub8" => 0b100,
        "sub16" => 0b101,
        "sax" => 0b110,
        _ => unreachable!(),
    };
    let (u, op2) = match prefix {
        "s" => (0, 0),
        "q" => (0, 1),
        "sh" => (0, 2),
        "u" => (1, 0),
        "uq" => (1, 1),
        "uh" => (1, 2),
        _ => unreachable!(),
    };
    (op1, u, op2)
}

/// Parallel add/subtract: 11111010 1 op1 Rn | 1111 Rd 0 U op2 Rm.
fn enc_par(mn: &str, d: u8, n: u8, m: u8) -> (u16, u16) {
    let (op1, u, op2) = par_fields(mn);
    (
        0xFA80 | op1 << 4 | n as u16,
        0xF000 | (d as u16) << 8 | u << 6 | op2 << 4 | m as u16,
    )
}

/// QADD/QDADD/QSUB/QDSUB Rd, Rm, Rn: 11111010 1000 Rn | 1111 Rd 10 op Rm.
fn enc_q(mn: &str, d: u8, m: u8, n: u8) -> (u16, u16) {
    let op = match mn {
        "qadd" => 0,
        "qdadd" => 1,
        "qsub" => 2,
        "qdsub" => 3,
        _ => unreachable!(),
    };
    (
        0xFA80 | n as u16,
        0xF080 | (d as u16) << 8 | op << 4 | m as u16,
    )
}

/// SSAT16/USAT16 Rd, #imm, Rn: 11110 0 11 U 01 0 Rn | 0 000 Rd 00 00 sat_imm.
fn enc_sat16(unsigned: bool, d: u8, sat_imm: u8, n: u8) -> (u16, u16) {
    (
        0xF320 | if unsigned { 0x80 } else { 0 } | n as u16,
        (d as u16) << 8 | sat_imm as u16,
    )
}

/// SEL Rd, Rn, Rm: 11111010 1010 Rn | 1111 Rd 1000 Rm.
fn enc_sel(d: u8, n: u8, m: u8) -> (u16, u16) {
    (0xFAA0 | n as u16, 0xF080 | (d as u16) << 8 | m as u16)
}

/// USADA8 (a != 15) / USAD8 (a = 15): 11111011 0111 Rn | Ra Rd 0000 Rm.
fn enc_usada8(d: u8, n: u8, m: u8, a: u8) -> (u16, u16) {
    (
        0xFB70 | n as u16,
        (a as u16) << 12 | (d as u16) << 8 | m as u16,
    )
}

/// PKHBT/PKHTB: 11101010 110 0 Rn | 0 imm3 Rd imm2 tb 0 Rm.
fn enc_pkh(tb: bool, d: u8, n: u8, m: u8, imm5: u8) -> (u16, u16) {
    let imm5 = imm5 as u16;
    (
        0xEAC0 | n as u16,
        (imm5 >> 2) << 12 | (d as u16) << 8 | (imm5 & 3) << 6 | (tb as u16) << 5 | m as u16,
    )
}

/// SXTAB16/UXTAB16 (n != 15) and SXTB16/UXTB16 (n = 15):
/// 11111010 001U Rn | 1111 Rd 1 0 rot Rm.
fn enc_xtb16(unsigned: bool, d: u8, n: u8, m: u8, rot: u8) -> (u16, u16) {
    (
        0xFA20 | (unsigned as u16) << 4 | n as u16,
        0xF080 | (d as u16) << 8 | (rot as u16) << 4 | m as u16,
    )
}

/// Multiply row: 11111011 0 op1 Rn | Ra Rd 00 op2 Rm.
fn enc_mul(op1: u16, op2: u16, d: u8, n: u8, m: u8, a: u8) -> (u16, u16) {
    (
        0xFB00 | op1 << 4 | n as u16,
        (a as u16) << 12 | (d as u16) << 8 | op2 << 4 | m as u16,
    )
}

/// Long multiply row: 11111011 1 op1 Rn | RdLo RdHi op2 Rm.
fn enc_long(op1: u16, op2: u16, lo: u8, hi: u8, n: u8, m: u8) -> (u16, u16) {
    (
        0xFB80 | op1 << 4 | n as u16,
        (lo as u16) << 12 | (hi as u16) << 8 | op2 << 4 | m as u16,
    )
}

/// `arm-none-eabi-as -mcpu=cortex-m33` output for one representative
/// of every DSP instruction form (operands r0, r1, r2[, r3]).
const ASSEMBLED: &[(&str, u16, u16)] = &[
    ("sadd16 r0, r1, r2", 0xFA91, 0xF002),
    ("qadd16 r0, r1, r2", 0xFA91, 0xF012),
    ("shadd16 r0, r1, r2", 0xFA91, 0xF022),
    ("uadd16 r0, r1, r2", 0xFA91, 0xF042),
    ("uqadd16 r0, r1, r2", 0xFA91, 0xF052),
    ("uhadd16 r0, r1, r2", 0xFA91, 0xF062),
    ("sasx r0, r1, r2", 0xFAA1, 0xF002),
    ("ssax r0, r1, r2", 0xFAE1, 0xF002),
    ("ssub16 r0, r1, r2", 0xFAD1, 0xF002),
    ("sadd8 r0, r1, r2", 0xFA81, 0xF002),
    ("ssub8 r0, r1, r2", 0xFAC1, 0xF002),
    ("usub8 r0, r1, r2", 0xFAC1, 0xF042),
    ("uqsax r0, r1, r2", 0xFAE1, 0xF052),
    ("qadd r0, r1, r2", 0xFA82, 0xF081),
    ("qsub r0, r1, r2", 0xFA82, 0xF0A1),
    ("qdadd r0, r1, r2", 0xFA82, 0xF091),
    ("qdsub r0, r1, r2", 0xFA82, 0xF0B1),
    ("ssat16 r0, #16, r1", 0xF321, 0x000F),
    ("ssat16 r0, #1, r1", 0xF321, 0x0000),
    ("usat16 r0, #15, r1", 0xF3A1, 0x000F),
    ("usat16 r0, #0, r1", 0xF3A1, 0x0000),
    ("sel r0, r1, r2", 0xFAA1, 0xF082),
    ("usad8 r0, r1, r2", 0xFB71, 0xF002),
    ("usada8 r0, r1, r2, r3", 0xFB71, 0x3002),
    ("pkhbt r0, r1, r2", 0xEAC1, 0x0002),
    ("pkhbt r0, r1, r2, lsl #5", 0xEAC1, 0x1042),
    ("pkhtb r0, r1, r2, asr #5", 0xEAC1, 0x1062),
    ("pkhtb r0, r1, r2, asr #32", 0xEAC1, 0x0022),
    ("sxtb16 r0, r1", 0xFA2F, 0xF081),
    ("sxtb16 r0, r1, ror #8", 0xFA2F, 0xF091),
    ("sxtab16 r0, r1, r2, ror #16", 0xFA21, 0xF0A2),
    ("uxtb16 r0, r1, ror #24", 0xFA3F, 0xF0B1),
    ("uxtab16 r0, r1, r2", 0xFA31, 0xF082),
    ("smulbb r0, r1, r2", 0xFB11, 0xF002),
    ("smulbt r0, r1, r2", 0xFB11, 0xF012),
    ("smultb r0, r1, r2", 0xFB11, 0xF022),
    ("smultt r0, r1, r2", 0xFB11, 0xF032),
    ("smlabb r0, r1, r2, r3", 0xFB11, 0x3002),
    ("smlatt r0, r1, r2, r3", 0xFB11, 0x3032),
    ("smulwb r0, r1, r2", 0xFB31, 0xF002),
    ("smulwt r0, r1, r2", 0xFB31, 0xF012),
    ("smlawb r0, r1, r2, r3", 0xFB31, 0x3002),
    ("smlawt r0, r1, r2, r3", 0xFB31, 0x3012),
    ("smlalbb r0, r1, r2, r3", 0xFBC2, 0x0183),
    ("smlaltt r0, r1, r2, r3", 0xFBC2, 0x01B3),
    ("smlalbt r0, r1, r2, r3", 0xFBC2, 0x0193),
    ("smuad r0, r1, r2", 0xFB21, 0xF002),
    ("smuadx r0, r1, r2", 0xFB21, 0xF012),
    ("smusd r0, r1, r2", 0xFB41, 0xF002),
    ("smusdx r0, r1, r2", 0xFB41, 0xF012),
    ("smlad r0, r1, r2, r3", 0xFB21, 0x3002),
    ("smladx r0, r1, r2, r3", 0xFB21, 0x3012),
    ("smlsd r0, r1, r2, r3", 0xFB41, 0x3002),
    ("smlsdx r0, r1, r2, r3", 0xFB41, 0x3012),
    ("smlald r0, r1, r2, r3", 0xFBC2, 0x01C3),
    ("smlaldx r0, r1, r2, r3", 0xFBC2, 0x01D3),
    ("smlsld r0, r1, r2, r3", 0xFBD2, 0x01C3),
    ("smlsldx r0, r1, r2, r3", 0xFBD2, 0x01D3),
    ("smmul r0, r1, r2", 0xFB51, 0xF002),
    ("smmulr r0, r1, r2", 0xFB51, 0xF012),
    ("smmla r0, r1, r2, r3", 0xFB51, 0x3002),
    ("smmlar r0, r1, r2, r3", 0xFB51, 0x3012),
    ("smmls r0, r1, r2, r3", 0xFB61, 0x3002),
    ("smmlsr r0, r1, r2, r3", 0xFB61, 0x3012),
];

/// `m` is `prefix` followed by exactly two of `b`/`t` (SMUL<x><y> etc.).
fn is_xy(m: &str, prefix: &str) -> bool {
    m.strip_prefix(prefix)
        .is_some_and(|xy| xy.len() == 2 && xy.bytes().all(|c| c == b'b' || c == b't'))
}

#[test]
fn encoders_reproduce_the_assembler() {
    let enc = |text: &str| -> (u16, u16) {
        let mn = text.split_whitespace().next().unwrap();
        match mn {
            m if is_xy(m, "smul") => {
                let (x, y) = (m.as_bytes()[4] == b't', m.as_bytes()[5] == b't');
                enc_mul(1, (x as u16) << 1 | y as u16, 0, 1, 2, 15)
            }
            m if is_xy(m, "smla") => {
                let (x, y) = (m.as_bytes()[4] == b't', m.as_bytes()[5] == b't');
                enc_mul(1, (x as u16) << 1 | y as u16, 0, 1, 2, 3)
            }
            "smulwb" | "smulwt" => enc_mul(3, (mn == "smulwt") as u16, 0, 1, 2, 15),
            "smlawb" | "smlawt" => enc_mul(3, (mn == "smlawt") as u16, 0, 1, 2, 3),
            m if is_xy(m, "smlal") => {
                let (x, y) = (m.as_bytes()[5] == b't', m.as_bytes()[6] == b't');
                enc_long(4, 0b1000 | (x as u16) << 1 | y as u16, 0, 1, 2, 3)
            }
            "smuad" | "smuadx" => enc_mul(2, (mn == "smuadx") as u16, 0, 1, 2, 15),
            "smusd" | "smusdx" => enc_mul(4, (mn == "smusdx") as u16, 0, 1, 2, 15),
            "smlad" | "smladx" => enc_mul(2, (mn == "smladx") as u16, 0, 1, 2, 3),
            "smlsd" | "smlsdx" => enc_mul(4, (mn == "smlsdx") as u16, 0, 1, 2, 3),
            "smlald" | "smlaldx" => enc_long(4, 0b1100 | (mn == "smlaldx") as u16, 0, 1, 2, 3),
            "smlsld" | "smlsldx" => enc_long(5, 0b1100 | (mn == "smlsldx") as u16, 0, 1, 2, 3),
            "smmul" | "smmulr" => enc_mul(5, (mn == "smmulr") as u16, 0, 1, 2, 15),
            "smmla" | "smmlar" => enc_mul(5, (mn == "smmlar") as u16, 0, 1, 2, 3),
            "smmls" | "smmlsr" => enc_mul(6, (mn == "smmlsr") as u16, 0, 1, 2, 3),
            "qadd" | "qsub" | "qdadd" | "qdsub" => enc_q(mn, 0, 1, 2),
            "ssat16" | "usat16" => {
                let imm: u8 = text
                    .split('#')
                    .nth(1)
                    .unwrap()
                    .split(',')
                    .next()
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap();
                if mn == "ssat16" {
                    enc_sat16(false, 0, imm - 1, 1)
                } else {
                    enc_sat16(true, 0, imm, 1)
                }
            }
            "sel" => enc_sel(0, 1, 2),
            "usad8" => enc_usada8(0, 1, 2, 15),
            "usada8" => enc_usada8(0, 1, 2, 3),
            "pkhbt" | "pkhtb" => {
                let sh: u8 = text
                    .split('#')
                    .nth(1)
                    .map_or(0, |s| s.trim().parse().unwrap());
                enc_pkh(mn == "pkhtb", 0, 1, 2, sh & 31)
            }
            "sxtb16" | "uxtb16" | "sxtab16" | "uxtab16" => {
                let rot: u8 = text
                    .split('#')
                    .nth(1)
                    .map_or(0, |s| s.trim().parse().unwrap());
                let (n, m) = if mn.contains("tab") { (1, 2) } else { (15, 1) };
                enc_xtb16(mn.starts_with('u'), 0, n, m, rot / 8)
            }
            _ => enc_par(mn, 0, 1, 2),
        }
    };
    for &(text, hw1, hw2) in ASSEMBLED {
        assert_eq!(enc(text), (hw1, hw2), "{text}");
    }
}

#[test]
fn every_assembled_dsp_word_decodes() {
    for &(text, hw1, hw2) in ASSEMBLED {
        let insn = decode(hw1, Some(hw2)).unwrap();
        assert!(
            !matches!(insn, DecodedInsn::Undefined { .. }),
            "{text} ({hw1:04X} {hw2:04X}) must decode, got {insn:?}"
        );
        assert_eq!(insn.width(), 4, "{text}");
    }
}

// --- Execution harness -----------------------------------------------------

/// Registers a DSP operand may use: R0-R12 and LR (SP/PC are
/// UNPREDICTABLE for every DSP instruction).
const GP: [u8; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14];
const NZCV: (bool, bool, bool, bool) = (true, false, true, false);

struct Run {
    pre: CpuState,
    post: CpuState,
}

impl Run {
    /// Operand value as seen by the instruction (post-aliasing).
    fn r(&self, reg: u8) -> u32 {
        self.pre.read_reg(reg)
    }
}

/// Write `regs` in order (later entries win on aliasing), set Q/GE, run
/// the one instruction at `BASE`.
fn run(hw1: u16, hw2: u16, regs: &[(u8, u32)], q: bool, ge: u8) -> Run {
    let mut bus = MockBus::new(BASE, 0x1000);
    bus.load(BASE, &hw1.to_le_bytes());
    bus.load(BASE + 2, &hw2.to_le_bytes());
    let mut s = CpuState {
        reg: {
            let mut reg = Registers::default();
            reg.set_sp_main(0x2000_0800);
            reg.set_pc(BASE);
            reg
        },
        ..Default::default()
    };
    for r in 0..15u8 {
        if r != 13 {
            s.write_reg(r, 0xA5A5_0000 | r as u32);
        }
    }
    for &(r, v) in regs {
        s.write_reg(r, v);
    }
    (s.apsr.n, s.apsr.z, s.apsr.c, s.apsr.v) = NZCV;
    s.apsr.q = q;
    s.apsr.ge = ge;
    let pre = s.clone();
    execute_one(&mut s, &mut bus, &()).expect("DSP instruction executes");
    Run { pre, post: s }
}

/// Assert the destination registers hold `dest`, every other register is
/// untouched, Q/GE match and NZCV/PC are as expected.
fn check(run: &Run, dest: &[(u8, u32)], q: bool, ge: u8) -> Result<(), TestCaseError> {
    for r in 0..15u8 {
        if r == 13 {
            continue;
        }
        let want = dest
            .iter()
            .rev()
            .find(|(d, _)| *d == r)
            .map_or(run.pre.read_reg(r), |(_, v)| *v);
        prop_assert_eq!(run.post.read_reg(r), want, "r{}", r);
    }
    prop_assert_eq!(run.post.apsr.q, q, "Q");
    prop_assert_eq!(run.post.apsr.ge, ge, "GE");
    let a = run.post.apsr;
    prop_assert_eq!((a.n, a.z, a.c, a.v), NZCV, "NZCV must be preserved");
    prop_assert_eq!(run.post.pc(), BASE + 4);
    Ok(())
}

fn reg() -> impl Strategy<Value = u8> {
    prop::sample::select(GP.to_vec())
}

/// Lane / saturation / carry boundary operands.
const EDGES: [u32; 20] = [
    0,
    1,
    0x7F,
    0x80,
    0xFF,
    0x7FFF,
    0x8000,
    0xFFFF,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
    0x7F7F_7F7F,
    0x8080_8080,
    0x0001_0001,
    0xFFFF_8000,
    0x8000_7FFF,
    0x8000_8000,
    0x7FFF_7FFF,
    0x0100_FF01,
    0xFFFF_FFFE,
];

/// Operand values biased towards lane and saturation boundaries.
fn val() -> impl Strategy<Value = u32> {
    prop_oneof![
        2 => any::<u32>(),
        1 => prop::sample::select(EDGES.to_vec()),
    ]
}

// --- Proptests vs the reference model ---------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn parallel_add_sub_matches_reference(
        mn in prop::sample::select(PARALLEL_MNEMONICS.to_vec()),
        (d, n, m) in (reg(), reg(), reg()),
        (vn, vm) in (val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        let (hw1, hw2) = enc_par(mn, d, n, m);
        let r = run(hw1, hw2, &[(n, vn), (m, vm)], q, ge);
        let (rd, ge_out) = parallel(mn, r.r(n), r.r(m), ge);
        check(&r, &[(d, rd)], q, ge_out)?;
    }

    #[test]
    fn saturating_arith_matches_reference(
        mn in prop::sample::select(vec!["qadd", "qsub", "qdadd", "qdsub"]),
        (d, m, n) in (reg(), reg(), reg()),
        (vm, vn) in (val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        let (hw1, hw2) = enc_q(mn, d, m, n);
        let r = run(hw1, hw2, &[(m, vm), (n, vn)], q, ge);
        let (rd, q_out) = qarith(mn, r.r(m), r.r(n), q);
        check(&r, &[(d, rd)], q_out, ge)?;
    }

    #[test]
    fn ssat16_usat16_match_reference(
        unsigned: bool,
        sat_imm in 0u8..16,
        (d, n) in (reg(), reg()),
        vn in val(),
        q: bool,
        ge in 0u8..16,
    ) {
        let (hw1, hw2) = enc_sat16(unsigned, d, sat_imm, n);
        let r = run(hw1, hw2, &[(n, vn)], q, ge);
        let (rd, q_out) = if unsigned {
            usat16(r.r(n), sat_imm as u32, q)
        } else {
            ssat16(r.r(n), sat_imm as u32 + 1, q)
        };
        check(&r, &[(d, rd)], q_out, ge)?;
    }

    #[test]
    fn sel_usad8_usada8_match_reference(
        form in 0u8..3,
        (d, n, m, a) in (reg(), reg(), reg(), reg()),
        (vn, vm, va) in (val(), val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        let ((hw1, hw2), regs) = match form {
            0 => (enc_sel(d, n, m), vec![(n, vn), (m, vm)]),
            1 => (enc_usada8(d, n, m, 15), vec![(n, vn), (m, vm)]),
            _ => (enc_usada8(d, n, m, a), vec![(n, vn), (m, vm), (a, va)]),
        };
        let r = run(hw1, hw2, &regs, q, ge);
        let rd = match form {
            0 => sel(r.r(n), r.r(m), ge),
            1 => usad8(r.r(n), r.r(m)),
            _ => usada8(r.r(n), r.r(m), r.r(a)),
        };
        check(&r, &[(d, rd)], q, ge)?;
    }

    #[test]
    fn pkh_matches_reference(
        tb: bool,
        imm5 in 0u8..32,
        (d, n, m) in (reg(), reg(), reg()),
        (vn, vm) in (val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        let (hw1, hw2) = enc_pkh(tb, d, n, m, imm5);
        let r = run(hw1, hw2, &[(n, vn), (m, vm)], q, ge);
        let rd = if tb {
            // DecodeImmShift('10', imm5): ASR #0 encodes ASR #32.
            pkhtb(r.r(n), r.r(m), if imm5 == 0 { 32 } else { imm5 as u32 })
        } else {
            pkhbt(r.r(n), r.r(m), imm5 as u32)
        };
        check(&r, &[(d, rd)], q, ge)?;
    }

    #[test]
    fn extend16_matches_reference(
        unsigned: bool,
        accumulate: bool,
        rot in 0u8..4,
        (d, n, m) in (reg(), reg(), reg()),
        (vn, vm) in (val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        let rn = if accumulate { n } else { 15 };
        let (hw1, hw2) = enc_xtb16(unsigned, d, rn, m, rot);
        let r = run(hw1, hw2, &[(n, vn), (m, vm)], q, ge);
        let acc = accumulate.then(|| r.r(n));
        let rd = if unsigned {
            uxtab16(acc, r.r(m), rot as u32 * 8)
        } else {
            sxtab16(acc, r.r(m), rot as u32 * 8)
        };
        check(&r, &[(d, rd)], q, ge)?;
    }

    #[test]
    fn halfword_and_word_multiplies_match_reference(
        word: bool,
        (n_top, m_top) in (any::<bool>(), any::<bool>()),
        accumulate: bool,
        (d, n, m, a) in (reg(), reg(), reg(), reg()),
        (vn, vm, va) in (val(), val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        let ra = if accumulate { a } else { 15 };
        let (hw1, hw2) = if word {
            enc_mul(3, m_top as u16, d, n, m, ra)
        } else {
            enc_mul(1, (n_top as u16) << 1 | m_top as u16, d, n, m, ra)
        };
        let r = run(hw1, hw2, &[(n, vn), (m, vm), (a, va)], q, ge);
        let acc = accumulate.then(|| r.r(a));
        let (rd, q_out) = if word {
            smlaw(r.r(n), r.r(m), acc, m_top, q)
        } else {
            smla_xy(r.r(n), r.r(m), acc, n_top, m_top, q)
        };
        check(&r, &[(d, rd)], q_out, ge)?;
    }

    #[test]
    fn dual_multiplies_match_reference(
        subtract: bool,
        exchange: bool,
        accumulate: bool,
        (d, n, m, a) in (reg(), reg(), reg(), reg()),
        (vn, vm, va) in (val(), val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        let ra = if accumulate { a } else { 15 };
        let op1 = if subtract { 4 } else { 2 };
        let (hw1, hw2) = enc_mul(op1, exchange as u16, d, n, m, ra);
        let r = run(hw1, hw2, &[(n, vn), (m, vm), (a, va)], q, ge);
        let acc = accumulate.then(|| r.r(a));
        let (rd, q_out) = if subtract {
            smlsd(r.r(n), r.r(m), acc, exchange, q)
        } else {
            smlad(r.r(n), r.r(m), acc, exchange, q)
        };
        check(&r, &[(d, rd)], q_out, ge)?;
    }

    #[test]
    fn long_dsp_multiplies_match_reference(
        form in 0u8..3,
        (x, y) in (any::<bool>(), any::<bool>()),
        (lo, hi, n, m) in (reg(), reg(), reg(), reg()),
        (vlo, vhi, vn, vm) in (val(), val(), val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        prop_assume!(lo != hi);
        let (hw1, hw2) = match form {
            0 => enc_long(4, 0b1000 | (x as u16) << 1 | y as u16, lo, hi, n, m),
            1 => enc_long(4, 0b1100 | x as u16, lo, hi, n, m),
            _ => enc_long(5, 0b1100 | x as u16, lo, hi, n, m),
        };
        let r = run(hw1, hw2, &[(n, vn), (m, vm), (lo, vlo), (hi, vhi)], q, ge);
        let (rlo, rhi) = match form {
            0 => smlal_xy(r.r(n), r.r(m), r.r(lo), r.r(hi), x, y),
            1 => smlald(r.r(n), r.r(m), r.r(lo), r.r(hi), false, x),
            _ => smlald(r.r(n), r.r(m), r.r(lo), r.r(hi), true, x),
        };
        check(&r, &[(lo, rlo), (hi, rhi)], q, ge)?;
    }

    #[test]
    fn most_significant_word_multiplies_match_reference(
        form in 0u8..3,
        round: bool,
        (d, n, m, a) in (reg(), reg(), reg(), reg()),
        (vn, vm, va) in (val(), val(), val()),
        q: bool,
        ge in 0u8..16,
    ) {
        let (hw1, hw2) = match form {
            0 => enc_mul(5, round as u16, d, n, m, 15),
            1 => enc_mul(5, round as u16, d, n, m, a),
            _ => enc_mul(6, round as u16, d, n, m, a),
        };
        let r = run(hw1, hw2, &[(n, vn), (m, vm), (a, va)], q, ge);
        let rd = match form {
            0 => smm(r.r(n), r.r(m), None, false, round),
            1 => smm(r.r(n), r.r(m), Some(r.r(a)), false, round),
            _ => smm(r.r(n), r.r(m), Some(r.r(a)), true, round),
        };
        check(&r, &[(d, rd)], q, ge)?;
    }
}

// --- Targeted edge cases -----------------------------------------------------

fn grid_check(what: &str, run: &Run, dest: &[(u8, u32)], q: bool, ge: u8) {
    if let Err(e) = check(run, dest, q, ge) {
        panic!("{what}: {e}");
    }
}

/// Every instruction form over every pair (and, for accumulating forms,
/// triple) of [`EDGES`] operands: deterministic coverage of the carry /
/// saturation / overflow boundaries that random operands rarely hit
/// (e.g. UADD16 0xFFFF + 1 setting GE exactly at 0x10000).
#[test]
fn edge_operand_grid_matches_reference() {
    for &a in &EDGES {
        for &b in &EDGES {
            let ab = [(1u8, a), (2u8, b)];
            for mn in PARALLEL_MNEMONICS {
                let (h1, h2) = enc_par(mn, 0, 1, 2);
                for ge in [0u8, 0b1010] {
                    let r = run(h1, h2, &ab, true, ge);
                    let (rd, g) = parallel(mn, a, b, ge);
                    grid_check(&format!("{mn} {a:#x} {b:#x}"), &r, &[(0, rd)], true, g);
                }
            }
            for mn in ["qadd", "qsub", "qdadd", "qdsub"] {
                let (h1, h2) = enc_q(mn, 0, 1, 2);
                let r = run(h1, h2, &ab, false, 0);
                let (rd, q) = qarith(mn, a, b, false);
                grid_check(&format!("{mn} {a:#x} {b:#x}"), &r, &[(0, rd)], q, 0);
            }
            for ge in 0..16u8 {
                let (h1, h2) = enc_sel(0, 1, 2);
                let r = run(h1, h2, &ab, false, ge);
                grid_check("sel", &r, &[(0, sel(a, b, ge))], false, ge);
            }
            let (h1, h2) = enc_usada8(0, 1, 2, 15);
            grid_check(
                "usad8",
                &run(h1, h2, &ab, false, 0),
                &[(0, usad8(a, b))],
                false,
                0,
            );
            for imm5 in 0..32u8 {
                let (h1, h2) = enc_pkh(false, 0, 1, 2, imm5);
                let r = run(h1, h2, &ab, false, 0);
                grid_check("pkhbt", &r, &[(0, pkhbt(a, b, imm5 as u32))], false, 0);
                let (h1, h2) = enc_pkh(true, 0, 1, 2, imm5);
                let sh = if imm5 == 0 { 32 } else { imm5 as u32 };
                let r = run(h1, h2, &ab, false, 0);
                grid_check("pkhtb", &r, &[(0, pkhtb(a, b, sh))], false, 0);
            }
            for rot in 0..4u8 {
                for unsigned in [false, true] {
                    let f = if unsigned { uxtab16 } else { sxtab16 };
                    let (h1, h2) = enc_xtb16(unsigned, 0, 1, 2, rot);
                    let r = run(h1, h2, &ab, false, 0);
                    grid_check(
                        "xtab16",
                        &r,
                        &[(0, f(Some(a), b, rot as u32 * 8))],
                        false,
                        0,
                    );
                }
            }
            for round in [false, true] {
                let (h1, h2) = enc_mul(5, round as u16, 0, 1, 2, 15);
                let r = run(h1, h2, &ab, false, 0);
                grid_check("smmul", &r, &[(0, smm(a, b, None, false, round))], false, 0);
            }
            for x in [false, true] {
                for y in [false, true] {
                    let (h1, h2) = enc_mul(1, (x as u16) << 1 | y as u16, 0, 1, 2, 15);
                    let (rd, q) = smla_xy(a, b, None, x, y, false);
                    grid_check("smulxy", &run(h1, h2, &ab, false, 0), &[(0, rd)], q, 0);
                }
                let (h1, h2) = enc_mul(3, x as u16, 0, 1, 2, 15);
                let (rd, q) = smlaw(a, b, None, x, false);
                grid_check("smulwy", &run(h1, h2, &ab, false, 0), &[(0, rd)], q, 0);
                for sub in [false, true] {
                    let (h1, h2) = enc_mul(if sub { 4 } else { 2 }, x as u16, 0, 1, 2, 15);
                    let f = if sub { smlsd } else { smlad };
                    let (rd, q) = f(a, b, None, x, false);
                    grid_check("smuad/smusd", &run(h1, h2, &ab, false, 0), &[(0, rd)], q, 0);
                }
            }
            for &c in &EDGES {
                let abc = [(1u8, a), (2u8, b), (3u8, c)];
                let what = format!("{a:#x} {b:#x} {c:#x}");
                for x in [false, true] {
                    for y in [false, true] {
                        let (h1, h2) = enc_mul(1, (x as u16) << 1 | y as u16, 0, 1, 2, 3);
                        let (rd, q) = smla_xy(a, b, Some(c), x, y, false);
                        grid_check(&what, &run(h1, h2, &abc, false, 0), &[(0, rd)], q, 0);
                        // SMLAL<x><y> R3(lo), R4(hi): RdHi = !c.
                        let (h1, h2) = enc_long(4, 0b1000 | (x as u16) << 1 | y as u16, 3, 4, 1, 2);
                        let r = run(h1, h2, &[(1, a), (2, b), (3, c), (4, !c)], false, 0);
                        let (lo, hi) = smlal_xy(a, b, c, !c, x, y);
                        grid_check(&what, &r, &[(3, lo), (4, hi)], false, 0);
                    }
                    let (h1, h2) = enc_mul(3, x as u16, 0, 1, 2, 3);
                    let (rd, q) = smlaw(a, b, Some(c), x, false);
                    grid_check(&what, &run(h1, h2, &abc, false, 0), &[(0, rd)], q, 0);
                    for sub in [false, true] {
                        let (h1, h2) = enc_mul(if sub { 4 } else { 2 }, x as u16, 0, 1, 2, 3);
                        let f = if sub { smlsd } else { smlad };
                        let (rd, q) = f(a, b, Some(c), x, false);
                        grid_check(&what, &run(h1, h2, &abc, false, 0), &[(0, rd)], q, 0);
                        let (h1, h2) =
                            enc_long(if sub { 5 } else { 4 }, 0b1100 | x as u16, 3, 4, 1, 2);
                        let r = run(
                            h1,
                            h2,
                            &[(1, a), (2, b), (3, c), (4, c ^ 0x8000_0000)],
                            false,
                            0,
                        );
                        let (lo, hi) = smlald(a, b, c, c ^ 0x8000_0000, sub, x);
                        grid_check(&what, &r, &[(3, lo), (4, hi)], false, 0);
                    }
                    // x doubles as the rounding bit for SMMLA / SMMLS.
                    for (op1, sub) in [(5, false), (6, true)] {
                        let (h1, h2) = enc_mul(op1, x as u16, 0, 1, 2, 3);
                        let rd = smm(a, b, Some(c), sub, x);
                        grid_check(&what, &run(h1, h2, &abc, false, 0), &[(0, rd)], false, 0);
                    }
                }
                let (h1, h2) = enc_usada8(0, 1, 2, 3);
                let rd = usada8(a, b, c);
                grid_check(&what, &run(h1, h2, &abc, false, 0), &[(0, rd)], false, 0);
            }
        }
        for sat_imm in 0..16u8 {
            for unsigned in [false, true] {
                let (h1, h2) = enc_sat16(unsigned, 0, sat_imm, 1);
                let r = run(h1, h2, &[(1, a)], false, 0);
                let (rd, q) = if unsigned {
                    usat16(a, sat_imm as u32, false)
                } else {
                    ssat16(a, sat_imm as u32 + 1, false)
                };
                grid_check("sat16", &r, &[(0, rd)], q, 0);
            }
        }
    }
}

#[test]
fn q_flag_is_sticky_and_only_set_on_saturation() {
    // QADD without saturation leaves Q clear; with saturation sets it;
    // a later non-saturating QADD does not clear it.
    let (hw1, hw2) = enc_q("qadd", 0, 1, 2);
    let r = run(hw1, hw2, &[(1, 5), (2, 6)], false, 0);
    assert!(!r.post.apsr.q);
    let r = run(hw1, hw2, &[(1, 0x7FFF_FFFF), (2, 1)], false, 0);
    assert_eq!(r.post.read_reg(0), 0x7FFF_FFFF);
    assert!(r.post.apsr.q);
    let r = run(hw1, hw2, &[(1, 5), (2, 6)], true, 0);
    assert!(r.post.apsr.q, "Q is sticky");
    // SMUAD 0x8000_8000 * 0x8000_8000 = 2^31 overflows and sets Q.
    let (hw1, hw2) = enc_mul(2, 0, 0, 1, 2, 15);
    let r = run(hw1, hw2, &[(1, 0x8000_8000), (2, 0x8000_8000)], false, 0);
    assert_eq!(r.post.read_reg(0), 0x8000_0000);
    assert!(r.post.apsr.q);
}

#[test]
fn ge_flags_from_usub8_drive_sel() {
    // USUB8 sets GE per byte for n >= m, SEL then picks the max bytes.
    let (s1, s2) = enc_par("usub8", 3, 1, 2);
    let r = run(s1, s2, &[(1, 0x10_80_05_FF), (2, 0x20_7F_05_00)], false, 0);
    assert_eq!(r.post.apsr.ge, 0b0111);
    let (h1, h2) = enc_sel(0, 1, 2);
    let r = run(
        h1,
        h2,
        &[(1, 0x10_80_05_FF), (2, 0x20_7F_05_00)],
        false,
        0b0111,
    );
    assert_eq!(r.post.read_reg(0), 0x20_80_05_FF);
}

#[test]
fn dsp_inside_it_block_is_conditional() {
    // ITE EQ; QADDEQ r0, r1, r2; QSUBNE r3, r1, r2 with Z = 0: only the
    // QSUB executes (no saturation, Q stays clear).
    let (q1, q2) = enc_q("qadd", 0, 1, 2);
    let (s1, s2) = enc_q("qsub", 3, 1, 2);
    let mut bus = MockBus::new(BASE, 0x1000);
    for (i, hw) in [0xBF0Cu16, q1, q2, s1, s2].iter().enumerate() {
        bus.load(BASE + 2 * i as u32, &hw.to_le_bytes());
    }
    let mut s = CpuState {
        reg: {
            let mut reg = Registers::default();
            reg.set_sp_main(0x2000_0800);
            reg.set_pc(BASE);
            reg
        },
        ..Default::default()
    };
    s.r[0] = 0xDEAD;
    s.r[1] = 0x7FFF_FFFF;
    s.r[2] = 1;
    s.apsr.z = false;
    for _ in 0..3 {
        execute_one(&mut s, &mut bus, &()).unwrap();
    }
    assert_eq!(s.r[0], 0xDEAD, "QADDEQ skipped");
    assert_eq!(s.r[3], 0x7FFF_FFFE, "QSUBNE executed");
    assert!(!s.apsr.q, "the skipped QADD must not saturate");
    assert_eq!(s.pc(), BASE + 10);
}

// --- MSR / MRS APSR mask handling ------------------------------------------

fn run_msr(hw2: u16, value: u32) -> CpuState {
    let (hw1, _) = (0xF380u16, 0);
    let r = run(hw1, hw2, &[(0, value)], false, 0b0101);
    r.post
}

#[test]
fn msr_apsr_g_writes_only_ge() {
    // msr APSR_g, r0 = F380 8400.
    let s = run_msr(0x8400, 0x000A_0000 | 0x0800_0000);
    assert_eq!(s.apsr.ge, 0b1010);
    assert!(!s.apsr.q, "Q not written by APSR_g");
    let a = s.apsr;
    assert_eq!((a.n, a.z, a.c, a.v), NZCV);
}

#[test]
fn msr_apsr_nzcvq_preserves_ge() {
    // msr APSR_nzcvq, r0 = F380 8800.
    let s = run_msr(0x8800, 0x4800_0000 | 0x000A_0000);
    let a = s.apsr;
    assert_eq!((a.n, a.z, a.c, a.v, a.q), (false, true, false, false, true));
    assert_eq!(a.ge, 0b0101, "GE preserved by APSR_nzcvq");
}

#[test]
fn msr_apsr_nzcvqg_writes_both() {
    // msr APSR_nzcvqg, r0 = F380 8C00.
    let s = run_msr(0x8C00, 0x9800_0000 | 0x0003_0000);
    let a = s.apsr;
    assert_eq!((a.n, a.z, a.c, a.v, a.q), (true, false, false, true, true));
    assert_eq!(a.ge, 0b0011);
}

#[test]
fn mrs_apsr_reads_ge_and_q() {
    // mrs r1, APSR = F3EF 8100.
    let r = run(0xF3EF, 0x8100, &[], true, 0b1001);
    assert_eq!(r.post.read_reg(1), 0xA000_0000 | 0x0800_0000 | 0x0009_0000);
}

#[test]
fn msr_unpredictable_masks_are_undefined() {
    for (name, hw2) in [
        ("mask = 00", 0x8000u16),
        ("APSR_g on MSP (mask != 10, SYSm > 3)", 0x8408),
        ("APSR_nzcvqg on PRIMASK", 0x8C10),
    ] {
        let insn = decode(0xF380, Some(hw2)).unwrap();
        assert!(
            matches!(insn, DecodedInsn::Undefined { .. }),
            "{name}: F380 {hw2:04X} decoded as {insn:?}"
        );
    }
}

#[test]
fn msr_sp_or_pc_source_is_undefined() {
    // MSR <spec_reg>, Rn with n IN {13, 15} is UNPREDICTABLE for every
    // mask/SYSm, including the APSR_g / APSR_nzcvqg forms.
    for (hw1, hw2) in [
        (0xF38Du16, 0x8400u16), // msr APSR_g, sp
        (0xF38F, 0x8C00),       // msr APSR_nzcvqg, pc
        (0xF38D, 0x8800),       // msr APSR_nzcvq, sp
        (0xF38F, 0x8808),       // msr MSP, pc
    ] {
        let insn = decode(hw1, Some(hw2)).unwrap();
        assert!(
            matches!(insn, DecodedInsn::Undefined { .. }),
            "{hw1:04X} {hw2:04X} decoded as {insn:?}"
        );
    }
}

// --- Decoder refusals ----------------------------------------------------------

/// UNPREDICTABLE register choices (SP/PC operands, Ra = SP, RdLo == RdHi,
/// SMMLS with Ra = PC) decode as `Undefined`.
#[test]
fn unpredictable_register_choices_are_undefined() {
    let cases: Vec<(&str, (u16, u16))> = vec![
        ("SADD16 Rd = SP", enc_par("sadd16", 13, 1, 2)),
        ("UQSUB8 Rn = PC", enc_par("uqsub8", 0, 15, 2)),
        ("SHASX Rm = SP", enc_par("shasx", 0, 1, 13)),
        ("QADD Rd = PC", enc_q("qadd", 15, 1, 2)),
        ("QDSUB Rn = SP", enc_q("qdsub", 0, 1, 13)),
        ("SEL Rm = PC", enc_sel(0, 1, 15)),
        ("USADA8 Ra = SP", enc_usada8(0, 1, 2, 13)),
        ("USAD8 Rd = SP", enc_usada8(13, 1, 2, 15)),
        ("SSAT16 Rd = SP", enc_sat16(false, 13, 3, 1)),
        ("USAT16 Rn = PC", enc_sat16(true, 0, 3, 15)),
        ("PKHBT Rn = SP", enc_pkh(false, 0, 13, 2, 0)),
        ("PKHTB Rm = PC", enc_pkh(true, 0, 1, 15, 4)),
        ("SXTAB16 Rn = SP", enc_xtb16(false, 0, 13, 2, 0)),
        ("UXTB16 Rd = PC", enc_xtb16(true, 15, 15, 2, 0)),
        ("SXTB16 Rm = SP", enc_xtb16(false, 0, 15, 13, 0)),
        ("SMLABB Ra = SP", enc_mul(1, 0, 0, 1, 2, 13)),
        ("SMULTT Rm = PC", enc_mul(1, 3, 0, 1, 15, 15)),
        ("SMLAWB Rn = SP", enc_mul(3, 0, 0, 13, 2, 3)),
        ("SMUAD Rd = SP", enc_mul(2, 0, 13, 1, 2, 15)),
        ("SMLSD Ra = SP", enc_mul(4, 0, 0, 1, 2, 13)),
        ("SMMUL Rn = PC", enc_mul(5, 0, 0, 15, 2, 15)),
        ("SMMLS Ra = PC", enc_mul(6, 0, 0, 1, 2, 15)),
        ("SMLALBB RdLo == RdHi", enc_long(4, 0b1000, 1, 1, 2, 3)),
        ("SMLALTB RdHi = SP", enc_long(4, 0b1010, 0, 13, 2, 3)),
        ("SMLALD Rm = PC", enc_long(4, 0b1100, 0, 1, 2, 15)),
        ("SMLSLDX RdLo = PC", enc_long(5, 0b1101, 15, 1, 2, 3)),
    ];
    let mut bad = Vec::new();
    for (name, (hw1, hw2)) in cases {
        let insn = decode(hw1, Some(hw2)).unwrap();
        if !matches!(insn, DecodedInsn::Undefined { .. }) {
            bad.push(format!("{name} ({hw1:04X} {hw2:04X}) decoded as {insn:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Unallocated rows of the DSP groups and SBO/SBZ violations stay
/// `Undefined` (they were `Undefined` before and are UNDEFINED or
/// CONSTRAINED UNPREDICTABLE; THUMB32_COVERAGE.md policy kind 2). Every
/// word is `<UNDEFINED>` / UNPREDICTABLE in objdump for armv8-m.main.
#[test]
fn unallocated_and_sbz_violations_are_undefined() {
    let cases: &[(&str, u16, u16)] = &[
        ("parallel op1 = 011", 0xFAB1, 0xF002),
        ("parallel op1 = 111", 0xFAF1, 0xF042),
        ("parallel signed op2 = 11", 0xFA91, 0xF032),
        ("parallel unsigned op2 = 11", 0xFA91, 0xF072),
        ("SEL row with op2 != 1000", 0xFAA1, 0xF092),
        ("multiply row hw2[7:6] != 00", 0xFB11, 0xF042),
        ("SMLAD/SMUAD op2 = 1x", 0xFB21, 0xF022),
        ("SMLAW/SMULW op2 = 1x", 0xFB31, 0xF022),
        ("SMLSD/SMUSD op2 = 1x", 0xFB41, 0xF032),
        ("SMMLA/SMMUL op2 = 1x", 0xFB51, 0xF022),
        ("USAD8 op2 != 00", 0xFB71, 0xF012),
        ("long multiply op1 = 100, op2 = 1110", 0xFBC2, 0x01E3),
        ("long multiply op1 = 101, op2 = 10xx", 0xFBD2, 0x0183),
        ("long multiply op1 = 101, op2 = 0000", 0xFBD2, 0x0103),
        ("SSAT16 hw2[5:4] != 00", 0xF321, 0x0010),
        ("USAT16 hw2[5] set", 0xF3A1, 0x0020),
        ("SSAT16 hw1[10] set", 0xF721, 0x000F),
        ("SXTB16 hw2[6] set", 0xFA2F, 0xF0C1),
        ("UXTAB16 hw2[6] set", 0xFA31, 0xF0C2),
        ("PKH S = 1", 0xEAD1, 0x0002),
        ("PKH hw2[4] (T) set", 0xEAC1, 0x0012),
    ];
    let mut bad = Vec::new();
    for &(name, hw1, hw2) in cases {
        let insn = decode(hw1, Some(hw2)).unwrap();
        if !matches!(insn, DecodedInsn::Undefined { .. }) {
            bad.push(format!("{name} ({hw1:04X} {hw2:04X}) decoded as {insn:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The DSP decoders must not steal the neighbouring base-ISA encodings.
#[test]
fn neighbouring_base_encodings_are_unchanged() {
    let cases: &[(&str, u16, u16)] = &[
        ("CLZ r0, r1", 0xFAB1, 0xF081),
        ("RBIT r0, r1", 0xFA91, 0xF0A1),
        ("REV.W r0, r1", 0xFA91, 0xF081),
        ("MUL.W r0, r1, r2", 0xFB01, 0xF002),
        ("UMAAL r0, r1, r2, r3", 0xFBE2, 0x0163),
        ("SMLAL r0, r1, r2, r3", 0xFBC2, 0x0103),
        ("SSAT r2, #8, r0, lsl #12", 0xF300, 0x3207),
        ("SXTB.W r0, r1", 0xFA4F, 0xF081),
        ("SDIV r0, r1, r2", 0xFB91, 0xF0F2),
    ];
    for &(name, hw1, hw2) in cases {
        let insn = decode(hw1, Some(hw2)).unwrap();
        let dbg = format!("{insn:?}");
        assert!(
            !matches!(insn, DecodedInsn::Undefined { .. }) && !dbg.starts_with("Dsp"),
            "{name} ({hw1:04X} {hw2:04X}) decoded as {dbg}"
        );
    }
}
