//! Phase R-4 coproc Step 3 (DCP steps A and B) — numeric layer.
//!
//! Runs the pico-sdk canned sequences of `hardware_dcp/dcp_canned.inc.S`
//! (step A: `dcp_dadd_m`, `dcp_dsub_m`, `dcp_dcmp_m`, `dcp_dclassify_m`;
//! step B: `dcp_dmul_m`, `dcp_fadd_m`, `dcp_fsub_m`, `dcp_fmul_m`,
//! `dcp_fxprod_m`, `dcp_fcmp_m`, `dcp_fclassify_m`, the int / uint / float /
//! double conversions and their rounding `_r_m` forms) on the DCP model
//! instruction by instruction — including the CPU `umull` / `umlal` / `movs`
//! steps of the multiply sequences, on a register file with the SDK
//! wrappers' register assignment — and compares the results with the
//! independent oracle in `dcp_oracle` (RNE, FTZ on input and output, default
//! NaN, saturating integer conversions with NaN → 0 — the FTZ / NaN /
//! conversion policies are HIL-unverified):
//!
//! * targeted vectors: every pair of a special-value table (±0, subnormals,
//!   min/max normal, 1 ± ulp, ±Inf, quiet / signalling / negative NaN, …,
//!   plus step-B under- / overflow and conversion edges);
//! * proptest biased to rounding boundaries (exponent differences around
//!   the 53-bit tie, exact half-ulp operands, ±k-ulp cancellation, exponent
//!   extremes, products at the FTZ / overflow thresholds, values next to
//!   integers and halves) as well as uniform bit patterns;
//! * interrupt injection: the SDK save (`PXMD`/`PYMD`/`REFD`), a complete
//!   clobbering operation and the SDK restore (`WXMD`/`WYMD`/`WEFD`) between
//!   every pair of instructions of a sequence must not change its result;
//! * an oracle self-check against host floats where the policies cannot
//!   differ from IEEE.

mod dcp_oracle;

use std::cmp::Ordering;

use essiun_rp2350::cpu::coproc::CoprocResponse;
use essiun_rp2350::cpu::dcp::{DcpInsn, DcpOp, DcpState, execute};
use proptest::prelude::*;

const FRAC: u64 = (1 << 52) - 1;

/// One step of a canned sequence on a 16-entry register file.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// MCRR: write `r[lo]`, `r[hi]`.
    W(DcpOp, usize, usize),
    /// CDP.
    C(DcpOp),
    /// MRRC: read into `r[lo]`, `r[hi]`.
    R2(DcpOp, usize, usize),
    /// MRC: read into `r[rt]`.
    R1(DcpOp, usize),
    /// `umull lo, hi, n, m`.
    Umull(usize, usize, usize, usize),
    /// `umlal lo, hi, n, m`.
    Umlal(usize, usize, usize, usize),
    /// `movs rd, #0`.
    Movs0(usize),
}

impl Step {
    /// The SDK macro spelling of the step's mnemonic.
    fn mnemonic(&self) -> String {
        match self {
            Step::W(op, ..) | Step::C(op) | Step::R2(op, ..) | Step::R1(op, ..) => {
                let s = format!("{op:?}").to_uppercase();
                s.split('(').next().unwrap().to_string()
            }
            Step::Umull(..) => "umull".into(),
            Step::Umlal(..) => "umlal".into(),
            Step::Movs0(_) => "movs".into(),
        }
    }
}

struct Machine {
    d: DcpState,
    r: [u32; 16],
}

fn exec(d: &mut DcpState, op: DcpOp, lo: u32, hi: u32) -> CoprocResponse {
    let insn = DcpInsn::r(op);
    execute(d, &insn.request(lo, hi)).unwrap_or_else(|f| panic!("{insn:?}: {f:?}"))
}

impl Machine {
    /// Execute one step (DCP reads land in their destination registers).
    fn step(&mut self, s: Step) {
        let d = &mut self.d;
        match s {
            Step::W(op, lo, hi) => {
                exec(d, op, self.r[lo], self.r[hi]);
            }
            Step::C(op) => {
                exec(d, op, 0, 0);
            }
            Step::R2(op, lo, hi) => match exec(d, op, 0, 0) {
                CoprocResponse::Pair { lo: l, hi: h } => {
                    self.r[lo] = l;
                    self.r[hi] = h;
                }
                other => panic!("{op:?}: {other:?}"),
            },
            Step::R1(op, rt) => match exec(d, op, 0, 0) {
                CoprocResponse::Word(w) => self.r[rt] = w,
                other => panic!("{op:?}: {other:?}"),
            },
            Step::Umull(lo, hi, n, m) => {
                let p = self.r[n] as u64 * self.r[m] as u64;
                self.r[lo] = p as u32;
                self.r[hi] = (p >> 32) as u32;
            }
            Step::Umlal(lo, hi, n, m) => {
                let acc = (self.r[hi] as u64) << 32 | self.r[lo] as u64;
                let p = acc.wrapping_add(self.r[n] as u64 * self.r[m] as u64);
                self.r[lo] = p as u32;
                self.r[hi] = (p >> 32) as u32;
            }
            Step::Movs0(rd) => self.r[rd] = 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Add,
    Sub,
    Cmp,
    Classify,
    Mul,
    FAdd,
    FSub,
    FMul,
    FxProd,
    FCmp,
    FClassify,
    F2D,
    D2F,
    I2D,
    U2D,
    I2F,
    U2F,
    D2I,
    D2U,
    D2IR,
    D2UR,
    F2I,
    F2U,
    F2IR,
    F2UR,
}

const ALL_OPS: [Op; 25] = [
    Op::Add,
    Op::Sub,
    Op::Cmp,
    Op::Classify,
    Op::Mul,
    Op::FAdd,
    Op::FSub,
    Op::FMul,
    Op::FxProd,
    Op::FCmp,
    Op::FClassify,
    Op::F2D,
    Op::D2F,
    Op::I2D,
    Op::U2D,
    Op::I2F,
    Op::U2F,
    Op::D2I,
    Op::D2U,
    Op::D2IR,
    Op::D2UR,
    Op::F2I,
    Op::F2U,
    Op::F2IR,
    Op::F2UR,
];

impl Op {
    /// The SDK canned macro.
    fn macro_name(self) -> &'static str {
        match self {
            Op::Add => "dcp_dadd_m",
            Op::Sub => "dcp_dsub_m",
            Op::Cmp => "dcp_dcmp_m",
            Op::Classify => "dcp_dclassify_m",
            Op::Mul => "dcp_dmul_m",
            Op::FAdd => "dcp_fadd_m",
            Op::FSub => "dcp_fsub_m",
            Op::FMul => "dcp_fmul_m",
            Op::FxProd => "dcp_fxprod_m",
            Op::FCmp => "dcp_fcmp_m",
            Op::FClassify => "dcp_fclassify_m",
            Op::F2D => "dcp_float2double_m",
            Op::D2F => "dcp_double2float_m",
            Op::I2D => "dcp_int2double_m",
            Op::U2D => "dcp_uint2double_m",
            Op::I2F => "dcp_int2float_m",
            Op::U2F => "dcp_uint2float_m",
            Op::D2I => "dcp_double2int_m",
            Op::D2U => "dcp_double2uint_m",
            Op::D2IR => "dcp_double2int_r_m",
            Op::D2UR => "dcp_double2uint_r_m",
            Op::F2I => "dcp_float2int_m",
            Op::F2U => "dcp_float2uint_m",
            Op::F2IR => "dcp_float2int_r_m",
            Op::F2UR => "dcp_float2uint_r_m",
        }
    }

    /// binary64 operands (`a` in r0:r1, `b` in r2:r3) vs 32-bit operands
    /// (`a` in r0, `b` in r1).
    fn double_inputs(self) -> bool {
        matches!(
            self,
            Op::Add
                | Op::Sub
                | Op::Cmp
                | Op::Classify
                | Op::Mul
                | Op::D2F
                | Op::D2I
                | Op::D2U
                | Op::D2IR
                | Op::D2UR
        )
    }
}

/// The canned sequence of `op` (pico-sdk dcp_canned.inc.S) with the
/// register assignment of the SDK wrappers (`double_aeabi_dcp.S` /
/// `float_aeabi_dcp.S`; `dcp_fxprod_m` has no wrapper: r0,r1,r0,r1,r2,r3).
fn sequence(op: Op) -> Vec<Step> {
    use DcpOp::*;
    use Step::*;
    let to_int = |w: DcpOp, lo: usize, hi: usize, n: DcpOp, r: DcpOp| {
        vec![W(w, lo, hi), C(Add0), C(Add1), C(n), R1(r, 0)]
    };
    match op {
        Op::Add => vec![
            W(Wxup, 0, 1),
            W(Wyup, 2, 3),
            C(Add0),
            C(Add1),
            C(Nrdd),
            R2(Rdda, 0, 1),
        ],
        Op::Sub => vec![
            W(Wxup, 0, 1),
            W(Wyup, 2, 3),
            C(Add0),
            C(Sub1),
            C(Nrdd),
            R2(Rdds, 0, 1),
        ],
        Op::Cmp => vec![W(Wxup, 0, 1), W(Wyup, 2, 3), C(Add0), R1(Rcmp, 0)],
        Op::Classify => vec![W(Wxup, 0, 1), R1(Rxvd, 0)],
        // __aeabi_dmul: dcp_dmul_m r0,r1,r0,r1,r2,r3,r0,r1,r2,r3,r4,r12,r14
        Op::Mul => vec![
            W(Wxup, 0, 1),
            W(Wyup, 2, 3),
            R2(Rxms(0), 0, 1),
            R2(Ryms(0), 2, 3),
            Umull(4, 12, 0, 2),
            Movs0(14),
            Umlal(12, 14, 0, 3),
            Umlal(12, 14, 1, 2),
            W(Wxms, 4, 12),
            Movs0(4),
            Umlal(14, 4, 1, 3),
            W(Wxmo, 14, 4),
            C(Nrdd),
            R2(Rddm, 0, 1),
        ],
        Op::FAdd => vec![W(Wxyu, 0, 1), C(Add0), C(Add1), C(Nrdf), R1(Rdfa, 0)],
        Op::FSub => vec![W(Wxyu, 0, 1), C(Add0), C(Sub1), C(Nrdf), R1(Rdfs, 0)],
        // __aeabi_fmul: dcp_fmul_m r0,r0,r1,r0,r1
        Op::FMul => vec![
            W(Wxyu, 0, 1),
            R2(Rxyh, 0, 1),
            Umull(0, 1, 0, 1),
            W(Wxfm, 0, 1),
            C(Nrdf),
            R1(Rdfm, 0),
        ],
        Op::FxProd => vec![
            W(Wxyu, 0, 1),
            R2(Rxyh, 2, 3),
            Umull(2, 3, 2, 3),
            W(Wxmo, 2, 3),
            C(Nrdd),
            R2(Rddm, 0, 1),
        ],
        Op::FCmp => vec![W(Wxyu, 0, 1), C(Add0), R1(Rcmp, 0)],
        Op::FClassify => vec![W(Wxyu, 0, 0), R1(Rxvd, 0)],
        Op::F2D => vec![W(Wxyu, 0, 0), C(Nrdd), R2(Rddg, 0, 1)],
        Op::D2F => vec![W(Wxup, 0, 1), C(Nrdf), R1(Rdfg, 0)],
        Op::I2D | Op::U2D => vec![
            W(if op == Op::I2D { Wxic } else { Wxuc }, 0, 0),
            C(Add0),
            C(Sub1),
            C(Nrdd),
            R2(Rdds, 0, 1),
        ],
        Op::I2F | Op::U2F => vec![
            W(if op == Op::I2F { Wxic } else { Wxuc }, 0, 0),
            C(Add0),
            C(Sub1),
            C(Nrdf),
            R1(Rdfs, 0),
        ],
        Op::D2I => to_int(Wxdc, 0, 1, Ntdc, Rdic),
        Op::D2U => to_int(Wxdc, 0, 1, Ntdc, Rduc),
        Op::D2IR => to_int(Wxdc, 0, 1, Nrdc, Rdic),
        Op::D2UR => to_int(Wxdc, 0, 1, Nrdc, Rduc),
        Op::F2I => to_int(Wxfc, 0, 0, Ntdc, Rdic),
        Op::F2U => to_int(Wxfc, 0, 0, Ntdc, Rduc),
        Op::F2IR => to_int(Wxfc, 0, 0, Nrdc, Rdic),
        Op::F2UR => to_int(Wxfc, 0, 0, Nrdc, Rduc),
    }
}

/// Keep the hand-transcribed sequences tied to the pinned pico-sdk submodule.
/// This guard needs the submodule but no toolchain; without the submodule it
/// skips locally and fails under `ESSIUN_REQUIRE_FIRMWARE=1`.
#[test]
fn sequence_matches_sdk_canned_macros() {
    let Some(path) = essiun_testkit::firmware::pico_sdk_source(
        "src/rp2_common/hardware_dcp/include/hardware/dcp_canned.inc.S",
    ) else {
        return;
    };
    let src = std::fs::read_to_string(path).expect("read pinned SDK canned macros");
    let body = |name: &str| -> Vec<String> {
        let start = src
            .lines()
            .position(|l| l.starts_with(&format!(".macro {name} ")))
            .unwrap_or_else(|| panic!("{name} not found"));
        src.lines()
            .skip(start + 1)
            .take_while(|l| l.trim() != ".endm")
            .map(|l| l.split_whitespace().next().unwrap().to_string())
            .collect()
    };
    for op in ALL_OPS {
        let ours: Vec<String> = sequence(op).iter().map(Step::mnemonic).collect();
        assert_eq!(ours, body(op.macro_name()), "{}", op.macro_name());
    }
    // RXMS / RYMS in dcp_dmul_m use shift 0.
    assert!(src.contains("  RXMS \\ra,\\rb,0\n  RYMS \\rc,\\rd,0\n  umull"));
}

/// Instrumented firmware may pre-empt a canned macro, but its other
/// instructions must retain the pinned SDK's register assignment and order.
#[test]
fn instrumented_expansions_match_sdk_canned_macros() {
    let Some(path) = essiun_testkit::firmware::pico_sdk_source(
        "src/rp2_common/hardware_dcp/include/hardware/dcp_canned.inc.S",
    ) else {
        return;
    };
    let sdk = std::fs::read_to_string(path).expect("read pinned SDK canned macros");
    let normalize = |line: &str| {
        line.split('@')
            .next()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    for (file, expected) in [
        ("dcp_ops.S", &["dcp_dsub_m", "dcp_dcmp_m"][..]),
        (
            "dcp_ops_b.S",
            &[
                "dcp_dmul_m",
                "dcp_double2int_m",
                "dcp_fmul_m",
                "dcp_fmul_m",
                "dcp_int2double_m",
            ][..],
        ),
    ] {
        let firmware = std::fs::read_to_string(format!(
            "{}/tests/firmware/{file}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .expect("read instrumented firmware");
        let mut marked = Vec::new();
        let mut current: Option<(String, Vec<String>, Vec<String>)> = None;
        for line in firmware.lines() {
            let trimmed = line.trim();
            if let Some(header) = trimmed.strip_prefix("@ sdk-expansion ") {
                assert!(current.is_none(), "nested expansion in {file}");
                let mut fields = header.split_whitespace();
                let name = fields.next().expect("expansion macro name").to_string();
                let args = fields
                    .next()
                    .expect("expansion arguments")
                    .split(',')
                    .map(str::to_string)
                    .collect();
                assert!(
                    fields.next().is_none(),
                    "extra expansion arguments in {file}"
                );
                current = Some((name, args, Vec::new()));
            } else if trimmed == "@ sdk-expansion-end" {
                let (name, args, actual) = current.take().expect("orphan expansion end");
                let definition = sdk
                    .lines()
                    .find(|line| line.starts_with(&format!(".macro {name} ")))
                    .unwrap_or_else(|| panic!("SDK macro {name} missing"));
                let params: Vec<_> = definition
                    .split_once(' ')
                    .unwrap()
                    .1
                    .split_once(' ')
                    .unwrap()
                    .1
                    .split(',')
                    .collect();
                assert_eq!(params.len(), args.len(), "{name} argument count");
                let mut substitutions: Vec<_> = params.iter().zip(&args).collect();
                // Longest first, so `\rz` cannot rewrite the prefix of `\rzl`.
                substitutions.sort_by_key(|(param, _)| std::cmp::Reverse(param.len()));
                let body = sdk
                    .lines()
                    .skip_while(|line| *line != definition)
                    .skip(1)
                    .take_while(|line| line.trim() != ".endm");
                let expanded: Vec<_> = body
                    .map(|line| {
                        let mut text = line.to_string();
                        for (param, arg) in &substitutions {
                            text = text.replace(&format!("\\{param}"), arg);
                        }
                        normalize(&text)
                    })
                    .filter(|line| !line.is_empty())
                    .collect();
                assert_eq!(actual, expanded, "{file}: {name}");
                marked.push(name);
            } else if let Some((_, _, actual)) = &mut current {
                let line = normalize(line);
                if !line.is_empty()
                    && !line.starts_with(".if ")
                    && line != ".endif"
                    && !line.starts_with("bl inner")
                {
                    actual.push(line);
                }
            }
        }
        assert!(current.is_none(), "unterminated expansion in {file}");
        assert_eq!(marked.len(), expected.len(), "{file} expansion count");
        assert_eq!(marked, expected, "{file} expansion macros");
    }
}

fn initial_regs(op: Op, a: u64, b: u64) -> [u32; 16] {
    let mut r = [0xDEAD_0000; 16];
    if op.double_inputs() {
        r[0] = a as u32;
        r[1] = (a >> 32) as u32;
        r[2] = b as u32;
        r[3] = (b >> 32) as u32;
    } else {
        r[0] = a as u32;
        r[1] = b as u32;
    }
    r
}

/// Result of a finished sequence: r0, or r1:r0 for a pair read.
fn result(op: Op, m: &Machine) -> u64 {
    match sequence(op).last() {
        Some(Step::R2(..)) => (m.r[1] as u64) << 32 | m.r[0] as u64,
        _ => m.r[0] as u64,
    }
}

/// Run a whole sequence on `d`; the result.
fn canned(d: &mut DcpState, op: Op, a: u64, b: u64) -> u64 {
    let mut m = Machine {
        d: *d,
        r: initial_regs(op, a, b),
    };
    for s in sequence(op) {
        m.step(s);
    }
    *d = m.d;
    assert!(!d.engaged(), "{op:?} must end disengaged");
    result(op, &m)
}

fn dcp(op: Op, a: u64, b: u64) -> u64 {
    canned(&mut DcpState::default(), op, a, b)
}

fn nzcv_of(o: Option<Ordering>) -> u64 {
    let nzcv = match o {
        None => 0b1001,
        Some(Ordering::Less) => 0b1000,
        Some(Ordering::Equal) => 0b1110,
        Some(Ordering::Greater) => 0b1010,
    };
    nzcv << 28
}

/// Expected RCMP word inside a dcmp sequence: N (engaged) always set.
fn expected_cmp(a: u64, b: u64) -> u64 {
    nzcv_of(dcp_oracle::cmp(a, b))
}

/// The oracle's answer for `op`.
fn expected(op: Op, a: u64, b: u64) -> u64 {
    use dcp_oracle as o;
    let (a32, b32) = (a as u32, b as u32);
    match op {
        Op::Add => o::add(a, b, false),
        Op::Sub => o::add(a, b, true),
        Op::Cmp => expected_cmp(a, b),
        Op::Classify => (o::classify(a) << 28) as u64,
        Op::Mul => o::mul(a, b),
        Op::FAdd => o::fadd(a32, b32, false) as u64,
        Op::FSub => o::fadd(a32, b32, true) as u64,
        Op::FMul => o::fmul(a32, b32) as u64,
        Op::FxProd => o::mul(o::f2d(a32), o::f2d(b32)),
        Op::FCmp => nzcv_of(o::fcmp(a32, b32)),
        Op::FClassify => (o::fclassify(a32) << 28) as u64,
        Op::F2D => o::f2d(a32),
        Op::D2F => o::d2f(a) as u64,
        Op::I2D => o::i2d(a32 as i32),
        Op::U2D => o::u2d(a32),
        Op::I2F => o::i2f(a32 as i32) as u64,
        Op::U2F => o::u2f(a32) as u64,
        Op::D2I => o::d2int(a, false).0 as u32 as u64,
        Op::D2U => o::d2int(a, false).1 as u64,
        Op::D2IR => o::d2int(a, true).0 as u32 as u64,
        Op::D2UR => o::d2int(a, true).1 as u64,
        Op::F2I => o::f2int(a32, false).0 as u32 as u64,
        Op::F2U => o::f2int(a32, false).1 as u64,
        Op::F2IR => o::f2int(a32, true).0 as u32 as u64,
        Op::F2UR => o::f2int(a32, true).1 as u64,
    }
}

fn check(op: Op, a: u64, b: u64) {
    assert_eq!(
        dcp(op, a, b),
        expected(op, a, b),
        "{op:?}({a:#018x}, {b:#018x})"
    );
}

const FLOAT_BINARY: [Op; 5] = [Op::FAdd, Op::FSub, Op::FMul, Op::FxProd, Op::FCmp];
const DOUBLE_UNARY: [Op; 6] = [Op::Classify, Op::D2F, Op::D2I, Op::D2U, Op::D2IR, Op::D2UR];
const FLOAT_UNARY: [Op; 6] = [Op::FClassify, Op::F2D, Op::F2I, Op::F2U, Op::F2IR, Op::F2UR];
const INT_UNARY: [Op; 4] = [Op::I2D, Op::U2D, Op::I2F, Op::U2F];

// ----- targeted vectors ----------------------------------------------------

#[test]
fn every_special_pair_matches_the_oracle() {
    let s = dcp_oracle::specials();
    for &a in &s {
        for &b in &s {
            for op in [Op::Add, Op::Sub, Op::Cmp] {
                check(op, a, b);
            }
        }
    }
}

#[test]
fn dmul_special_pairs_match_the_oracle() {
    let s = dcp_oracle::specials_b();
    for &a in &s {
        for &b in &s {
            check(Op::Mul, a, b);
        }
    }
}

#[test]
fn single_precision_special_pairs_match_the_oracle() {
    let s = dcp_oracle::specials_f32();
    for &a in &s {
        for &b in &s {
            for op in FLOAT_BINARY {
                check(op, a as u64, b as u64);
            }
        }
    }
}

#[test]
fn unary_specials_match_the_oracle() {
    for a in dcp_oracle::specials_b() {
        for op in DOUBLE_UNARY {
            check(op, a, 0);
        }
    }
    for a in dcp_oracle::specials_f32() {
        for op in FLOAT_UNARY {
            check(op, a as u64, 0);
        }
    }
    for a in dcp_oracle::specials_int() {
        for op in INT_UNARY {
            check(op, a as u64, 0);
        }
    }
}

/// Integer conversion edges pinned without the oracle (the SDK-observable
/// contract of `__aeabi_d2iz` / `d2uiz` / `f2iz` / `f2uiz`).
#[test]
fn integer_conversion_edges() {
    let d = |op, v: f64| dcp(op, v.to_bits(), 0) as u32;
    assert_eq!(d(Op::D2I, -3.7) as i32, -3, "truncates towards zero");
    assert_eq!(d(Op::D2I, 3.7), 3);
    assert_eq!(d(Op::D2IR, 2.5), 2, "ties to even");
    assert_eq!(d(Op::D2IR, 3.5), 4);
    assert_eq!(d(Op::D2IR, -2.5) as i32, -2);
    assert_eq!(d(Op::D2I, 2147483648.0), i32::MAX as u32);
    assert_eq!(d(Op::D2I, -2147483648.9) as i32, i32::MIN);
    assert_eq!(d(Op::D2I, -2147483649.0) as i32, i32::MIN);
    assert_eq!(d(Op::D2U, -0.9), 0);
    assert_eq!(d(Op::D2U, -1.0), 0);
    assert_eq!(d(Op::D2U, 4294967295.9), u32::MAX);
    assert_eq!(d(Op::D2U, 4294967296.0), u32::MAX);
    assert_eq!(d(Op::D2U, f64::INFINITY), u32::MAX);
    assert_eq!(d(Op::D2I, f64::NEG_INFINITY) as i32, i32::MIN);
    assert_eq!(d(Op::D2I, f64::NAN), 0);
    assert_eq!(d(Op::D2U, -f64::NAN), 0);
    let f = |op, v: f32| dcp(op, v.to_bits() as u64, 0) as u32;
    assert_eq!(f(Op::F2I, -3.75) as i32, -3);
    assert_eq!(f(Op::F2IR, 0.5), 0);
    assert_eq!(f(Op::F2IR, 1.5), 2);
    assert_eq!(f(Op::F2U, 3e9), 3_000_000_000);
    assert_eq!(f(Op::F2I, 3e9), i32::MAX as u32);
    assert_eq!(f(Op::F2I, f32::NAN), 0);
}

#[test]
fn oracle_matches_host_floats_on_the_special_tables() {
    let s = dcp_oracle::specials_b();
    for &a in &s {
        for &b in &s {
            for sub in [false, true] {
                if let Some(host) = dcp_oracle::host_matches(a, b, sub) {
                    assert_eq!(dcp_oracle::add(a, b, sub), host, "{a:#x} {b:#x} {sub}");
                }
            }
            if let Some(host) = dcp_oracle::host_mul(a, b) {
                assert_eq!(dcp_oracle::mul(a, b), host, "{a:#x} * {b:#x}");
            }
        }
        if let Some(host) = dcp_oracle::host_d2f(a) {
            assert_eq!(dcp_oracle::d2f(a), host, "d2f {a:#x}");
        }
    }
    let f = dcp_oracle::specials_f32();
    for &a in &f {
        for &b in &f {
            for op in 0..3u8 {
                if let Some(host) = dcp_oracle::host_f32(a, b, op) {
                    let ours = match op {
                        0 => dcp_oracle::fadd(a, b, false),
                        1 => dcp_oracle::fadd(a, b, true),
                        _ => dcp_oracle::fmul(a, b),
                    };
                    assert_eq!(ours, host, "{a:#x} op{op} {b:#x}");
                }
            }
        }
        let x = f32::from_bits(a);
        if !x.is_nan() && !x.is_subnormal() {
            assert_eq!(dcp_oracle::f2d(a), (x as f64).to_bits(), "f2d {a:#x}");
        }
    }
}

// ----- interrupt injection -------------------------------------------------

/// SDK generic_save_state (PXMD, PYMD, REFD) / generic_restore_state (WXMD,
/// WYMD, WEFD), around a complete clobbering operation, inserted after
/// `point` steps of `op` (CPU steps included). Returns the result and the
/// final engaged flag.
fn interrupted(op: Op, a: u64, b: u64, point: usize, isr: (Op, u64, u64)) -> (u64, bool) {
    use DcpOp::*;
    let seq = sequence(op);
    let mut m = Machine {
        d: DcpState::default(),
        r: initial_regs(op, a, b),
    };
    let pair = |r: CoprocResponse| match r {
        CoprocResponse::Pair { lo, hi } => (lo, hi),
        other => panic!("{other:?}"),
    };
    let run = |d: &mut DcpState, insn: DcpInsn, (lo, hi): (u32, u32)| {
        execute(d, &insn.request(lo, hi)).unwrap()
    };
    for (i, step) in seq.iter().enumerate() {
        if i == point {
            let d = &mut m.d;
            let xm = pair(run(d, DcpInsn::p(Rxmd), (0, 0)));
            let ym = pair(run(d, DcpInsn::p(Rymd), (0, 0)));
            let efd = pair(run(d, DcpInsn::r(Refd), (0, 0)));
            // The ISR's own operation sees a DCP in an arbitrary state; the
            // SDK wrappers check `engaged` (PCMP) and saved above. The ISR
            // preserves the CPU registers (exception stacking + AAPCS).
            let isr_result = canned(d, isr.0, isr.1, isr.2);
            assert_eq!(isr_result, dcp(isr.0, isr.1, isr.2), "ISR result");
            run(d, DcpInsn::r(Wxmd), xm);
            run(d, DcpInsn::r(Wymd), ym);
            run(d, DcpInsn::r(Wefd), efd);
        }
        m.step(*step);
    }
    (result(op, &m), m.d.engaged())
}

fn check_interrupted(op: Op, a: u64, b: u64, isr: (Op, u64, u64)) {
    let clean = dcp(op, a, b);
    let len = sequence(op).len();
    // Point 0 = before the first instruction (engaged clear): the save is
    // skipped by the SDK, but saving anyway must also be harmless.
    for point in 0..len {
        let (r, engaged) = interrupted(op, a, b, point, isr);
        assert_eq!(
            r, clean,
            "{op:?}({a:#x}, {b:#x}) interrupted after {point} by {isr:?}"
        );
        assert!(!engaged);
    }
}

/// ISR operations: each leaves the DCP in a different shape.
fn isrs() -> [(Op, u64, u64); 8] {
    [
        (Op::Sub, 0x3FF << 52, 0x7FF << 52),
        (Op::Add, 0xC00 << 52, 1 << 52 | 1),
        (Op::Cmp, 0x7FF8 << 48, 0),
        (Op::Classify, 1 << 63, 0),
        (Op::Mul, 0x3FB999999999999A, 0xC00 << 52 | 7),
        (Op::FMul, 0x3DCC_CCCD, 0xC000_0001),
        (Op::D2I, (-3.75f64).to_bits(), 0),
        (Op::I2F, 0x0100_0001, 0),
    ]
}

#[test]
fn save_restore_between_every_instruction_preserves_results() {
    let s = dcp_oracle::specials_b();
    let f = dcp_oracle::specials_f32();
    let isrs = isrs();
    for (i, &a) in s.iter().enumerate() {
        for (j, &b) in s.iter().enumerate().step_by(5) {
            let isr = isrs[(i + j) % isrs.len()];
            for op in [Op::Add, Op::Sub, Op::Cmp, Op::Mul] {
                check_interrupted(op, a, b, isr);
            }
        }
        for op in DOUBLE_UNARY {
            check_interrupted(op, a, 0, isrs[i % isrs.len()]);
        }
    }
    for (i, &a) in f.iter().enumerate() {
        for (j, &b) in f.iter().enumerate().step_by(3) {
            let isr = isrs[(i + j) % isrs.len()];
            for op in FLOAT_BINARY {
                check_interrupted(op, a as u64, b as u64, isr);
            }
        }
        for op in FLOAT_UNARY {
            check_interrupted(op, a as u64, 0, isrs[i % isrs.len()]);
        }
    }
    for (i, a) in dcp_oracle::specials_int().into_iter().enumerate() {
        for op in INT_UNARY {
            check_interrupted(op, a as u64, 0, isrs[i % isrs.len()]);
        }
    }
}

// ----- proptest ------------------------------------------------------------

fn exponent() -> BoxedStrategy<u64> {
    prop_oneof![
        4 => 0..=0x7FFu64,
        2 => 0x3F0..0x410u64,
        1 => Just(0u64),
        1 => Just(1u64),
        1 => Just(2u64),
        1 => Just(0x7FDu64),
        1 => Just(0x7FEu64),
        1 => Just(0x7FFu64),
    ]
    .boxed()
}

fn fraction() -> BoxedStrategy<u64> {
    prop_oneof![
        4 => any::<u64>().prop_map(|f| f & FRAC),
        1 => Just(0u64),
        1 => Just(1u64),
        1 => Just(FRAC),
        1 => Just(FRAC - 1),
        1 => Just(1u64 << 51),
        1 => (0..52u32).prop_map(|s| 1u64 << s),
        1 => (0..52u32).prop_map(|s| FRAC >> s),
    ]
    .boxed()
}

fn operand() -> BoxedStrategy<u64> {
    (any::<bool>(), exponent(), fraction())
        .prop_map(|(s, e, f)| (s as u64) << 63 | e << 52 | f)
        .boxed()
}

/// Operand pairs biased to rounding and cancellation boundaries.
fn operand_pair() -> BoxedStrategy<(u64, u64)> {
    prop_oneof![
        // Independent operands (uniform and special-heavy).
        2 => (operand(), operand()),
        1 => (any::<u64>(), any::<u64>()),
        // Exponent difference around the tie / sticky region.
        3 => (operand(), 0..70u64, fraction(), any::<bool>()).prop_map(|(a, d, f, s)| {
            let e = ((a >> 52) & 0x7FF).saturating_sub(d);
            (a, (s as u64) << 63 | e << 52 | f)
        }),
        // Effective-add carry-out meeting a sticky-only tie: x in the top
        // few ulps of its binade plus a same-sign addend 1..60 binades down
        // with a sparse fraction whose lsb is set (the sticky bit must
        // survive NRDD's carry-out shift).
        2 => (any::<bool>(), 1..0x7FEu64, 0..8u64, 1..=60u64, 0..512u64, any::<bool>())
            .prop_map(|(s, e, k, d, hi, flip)| {
                let a = (s as u64) << 63 | e << 52 | (FRAC - k);
                let b = (s as u64) << 63 | e.saturating_sub(d) << 52 | hi << 43 | 1;
                if flip { (b, a) } else { (a, b) }
            }),
        // ±k ulp neighbours with either sign: cancellation, near-ties.
        3 => (operand(), -4i64..=4, any::<bool>()).prop_map(|(a, k, flip)| {
            let b = (a as i64).wrapping_add(k) as u64;
            (a, if flip { b ^ 1 << 63 } else { b })
        }),
    ]
    .boxed()
}

/// dmul pairs whose product exponent sits at the FTZ (result biased
/// exponent ≈ 1) or overflow (≈ 0x7FE) threshold, plus generic pairs.
fn mul_pair() -> BoxedStrategy<(u64, u64)> {
    prop_oneof![
        2 => operand_pair(),
        3 => (any::<bool>(), 1..0x7FFu64, fraction(), any::<bool>(), fraction(), -3i64..=3, any::<bool>())
            .prop_map(|(sa, ea, fa, sb, fb, d, high)| {
                // biased(a·b) ≈ ea + eb - 1023 (+1 on mantissa carry).
                let target = if high { 0x7FE + 1023 } else { 1 + 1023 };
                let eb = (target - ea as i64 + d).clamp(1, 0x7FE) as u64;
                ((sa as u64) << 63 | ea << 52 | fa, (sb as u64) << 63 | eb << 52 | fb)
            }),
    ]
    .boxed()
}

fn f32_operand() -> BoxedStrategy<u32> {
    prop_oneof![
        2 => any::<u32>(),
        3 => (any::<bool>(), prop_oneof![0..=0xFFu32, 0x70..0x90u32, Just(0u32), Just(1), Just(0xFE), Just(0xFF)],
              prop_oneof![any::<u32>().prop_map(|f| f & 0x7F_FFFF), Just(0u32), Just(1), Just(0x7F_FFFF), (0..23u32).prop_map(|s| 1 << s)])
            .prop_map(|(s, e, f)| (s as u32) << 31 | e << 23 | f),
    ]
    .boxed()
}

fn f32_pair() -> BoxedStrategy<(u32, u32)> {
    prop_oneof![
        3 => (f32_operand(), f32_operand()),
        2 => (f32_operand(), 0..30u32, any::<u32>(), any::<bool>()).prop_map(|(a, d, f, s)| {
            let e = ((a >> 23) & 0xFF).saturating_sub(d);
            (a, (s as u32) << 31 | e << 23 | (f & 0x7F_FFFF))
        }),
        2 => (f32_operand(), -4i32..=4, any::<bool>()).prop_map(|(a, k, flip)| {
            let b = (a as i32).wrapping_add(k) as u32;
            (a, if flip { b ^ 1 << 31 } else { b })
        }),
    ]
    .boxed()
}

/// binary64 values next to integers and halves (conversion rounding).
fn near_int() -> BoxedStrategy<u64> {
    prop_oneof![
        2 => operand(),
        3 => (-(1i64 << 33)..(1i64 << 33), 0..6u8).prop_map(|(i, k)| {
            let v = i as f64;
            let v = match k {
                0 => v,
                1 => v + 0.5,
                2 => v - 0.5,
                3 => f64::from_bits((v + 0.5).to_bits() + 1),
                4 => f64::from_bits((v + 0.5).to_bits().wrapping_sub(1)),
                _ => v + 0.25,
            };
            v.to_bits()
        }),
    ]
    .boxed()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(20_000))]

    #[test]
    fn canned_add_sub_cmp_match_the_oracle((a, b) in operand_pair()) {
        prop_assert_eq!(dcp(Op::Add, a, b), dcp_oracle::add(a, b, false));
        prop_assert_eq!(dcp(Op::Sub, a, b), dcp_oracle::add(a, b, true));
        prop_assert_eq!(dcp(Op::Cmp, a, b), expected_cmp(a, b));
    }

    #[test]
    fn canned_classify_matches_the_oracle(a in operand()) {
        prop_assert_eq!(dcp(Op::Classify, a, 0), (dcp_oracle::classify(a) << 28) as u64);
    }

    #[test]
    fn canned_dmul_matches_the_oracle((a, b) in mul_pair()) {
        prop_assert_eq!(dcp(Op::Mul, a, b), dcp_oracle::mul(a, b));
    }

    #[test]
    fn canned_single_precision_matches_the_oracle((a, b) in f32_pair()) {
        for op in FLOAT_BINARY {
            prop_assert_eq!(dcp(op, a as u64, b as u64), expected(op, a as u64, b as u64), "{:?}", op);
        }
        for op in FLOAT_UNARY {
            prop_assert_eq!(dcp(op, a as u64, 0), expected(op, a as u64, 0), "{:?}", op);
        }
    }

    #[test]
    fn canned_conversions_match_the_oracle(a in near_int(), i in any::<u32>()) {
        for op in DOUBLE_UNARY {
            prop_assert_eq!(dcp(op, a, 0), expected(op, a, 0), "{:?}", op);
        }
        for op in INT_UNARY {
            prop_assert_eq!(dcp(op, i as u64, 0), expected(op, i as u64, 0), "{:?}", op);
        }
    }

    #[test]
    fn oracle_matches_host_f64_where_policies_agree((a, b) in operand_pair(), sub in any::<bool>()) {
        if let Some(host) = dcp_oracle::host_matches(a, b, sub) {
            prop_assert_eq!(dcp_oracle::add(a, b, sub), host);
        }
        if let Some(host) = dcp_oracle::host_mul(a, b) {
            prop_assert_eq!(dcp_oracle::mul(a, b), host);
        }
        if let Some(host) = dcp_oracle::host_d2f(a) {
            prop_assert_eq!(dcp_oracle::d2f(a), host);
        }
    }

    #[test]
    fn oracle_matches_host_f32_where_policies_agree((a, b) in f32_pair()) {
        for op in 0..3u8 {
            if let Some(host) = dcp_oracle::host_f32(a, b, op) {
                let ours = match op {
                    0 => dcp_oracle::fadd(a, b, false),
                    1 => dcp_oracle::fadd(a, b, true),
                    _ => dcp_oracle::fmul(a, b),
                };
                prop_assert_eq!(ours, host);
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn interrupt_injection_preserves_results(
        (a, b) in mul_pair(),
        (fa, fb) in f32_pair(),
        (c, e) in operand_pair(),
        op in 0..ALL_OPS.len(),
        isr in 0..ALL_OPS.len(),
    ) {
        let (op, isr) = (ALL_OPS[op], ALL_OPS[isr]);
        let operands = |o: Op, x: u64, y: u64, fx: u32, fy: u32| {
            if o.double_inputs() { (x, y) } else { (fx as u64, fy as u64) }
        };
        let (x, y) = operands(op, a, b, fa, fb);
        let (ix, iy) = operands(isr, c, e, fb, fa);
        check_interrupted(op, x, y, (isr, ix, iy));
    }
}
