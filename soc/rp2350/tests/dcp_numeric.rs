//! Phase R-4 coproc Step 3 (DCP step A) — numeric layer.
//!
//! Runs the pico-sdk canned sequences (`dcp_dadd_m`, `dcp_dsub_m`,
//! `dcp_dcmp_m`, `dcp_dclassify_m` of `hardware_dcp/dcp_canned.inc.S`) on
//! the DCP model instruction by instruction and compares the results with
//! the independent big-integer oracle in `dcp_oracle` (RNE, FTZ on input and
//! output, default NaN — the FTZ / NaN policies are HIL-unverified):
//!
//! * targeted vectors: every pair of a special-value table (±0, subnormals,
//!   min/max normal, 1 ± ulp, ±Inf, quiet / signalling / negative NaN, …);
//! * proptest biased to rounding boundaries (exponent differences around
//!   the 53-bit tie, exact half-ulp operands, ±k-ulp cancellation, exponent
//!   extremes) as well as uniform bit patterns;
//! * interrupt injection: the SDK save (`PXMD`/`PYMD`/`REFD`), a complete
//!   clobbering operation and the SDK restore (`WXMD`/`WYMD`/`WEFD`) between
//!   every pair of instructions of a sequence must not change its result;
//! * an oracle self-check against host `f64` where the policies cannot
//!   differ from IEEE.

mod dcp_oracle;

use std::cmp::Ordering;

use essiun_rp2350::cpu::coproc::CoprocResponse;
use essiun_rp2350::cpu::dcp::{DcpInsn, DcpOp, DcpState, execute};
use proptest::prelude::*;

const FRAC: u64 = (1 << 52) - 1;

/// One step of a canned sequence: an instruction plus its MCRR operand.
#[derive(Clone, Copy, Debug)]
struct Step(DcpInsn, u64);

fn run(d: &mut DcpState, Step(insn, operand): Step) -> CoprocResponse {
    execute(d, &insn.request(operand as u32, (operand >> 32) as u32))
        .unwrap_or_else(|f| panic!("{insn:?}: {f:?}"))
}

fn value(r: CoprocResponse) -> u64 {
    match r {
        CoprocResponse::Pair { lo, hi } => (hi as u64) << 32 | lo as u64,
        CoprocResponse::Word(w) => w as u64,
        other => panic!("no value: {other:?}"),
    }
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Add,
    Sub,
    Cmp,
    Classify,
}

/// The canned sequence of `op` (pico-sdk dcp_canned.inc.S).
fn sequence(op: Op, a: u64, b: u64) -> Vec<Step> {
    use DcpOp::*;
    let r = DcpInsn::r;
    match op {
        Op::Add => vec![
            Step(r(Wxup), a),
            Step(r(Wyup), b),
            Step(r(Add0), 0),
            Step(r(Add1), 0),
            Step(r(Nrdd), 0),
            Step(r(Rdda), 0),
        ],
        Op::Sub => vec![
            Step(r(Wxup), a),
            Step(r(Wyup), b),
            Step(r(Add0), 0),
            Step(r(Sub1), 0),
            Step(r(Nrdd), 0),
            Step(r(Rdds), 0),
        ],
        Op::Cmp => vec![
            Step(r(Wxup), a),
            Step(r(Wyup), b),
            Step(r(Add0), 0),
            Step(r(Rcmp), 0),
        ],
        Op::Classify => vec![Step(r(Wxup), a), Step(r(Rxvd), 0)],
    }
}

/// Guard: `sequence()` is a hand transcription of the SDK macros, so check
/// it against the vendored `dcp_canned.inc.S` (byte-identical to pico-sdk)
/// — this layer must not silently drift from the SDK when the toolchain
/// (and hence `dcp_e2e`) is unavailable.
#[test]
fn sequence_matches_vendored_sdk_canned_macros() {
    let src = include_str!("firmware/pico_sdk_dcp/dcp_canned.inc.S");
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
    for (name, op) in [
        ("dcp_dadd_m", Op::Add),
        ("dcp_dsub_m", Op::Sub),
        ("dcp_dcmp_m", Op::Cmp),
        ("dcp_dclassify_m", Op::Classify),
    ] {
        let ours: Vec<String> = sequence(op, 0, 0)
            .iter()
            .map(|Step(insn, _)| {
                assert!(!insn.peek, "canned sequences use R forms only");
                format!("{:?}", insn.op).to_uppercase()
            })
            .collect();
        assert_eq!(ours, body(name), "{name}");
    }
}

/// Run a whole sequence; the terminal read's value.
fn canned(d: &mut DcpState, op: Op, a: u64, b: u64) -> u64 {
    let mut last = 0;
    for step in sequence(op, a, b) {
        last = value_or_zero(run(d, step));
    }
    assert!(!d.engaged(), "{op:?} must end disengaged");
    last
}

fn value_or_zero(r: CoprocResponse) -> u64 {
    match r {
        CoprocResponse::Done => 0,
        r => value(r),
    }
}

fn dcp(op: Op, a: u64, b: u64) -> u64 {
    canned(&mut DcpState::default(), op, a, b)
}

/// Expected RCMP word inside a dcmp sequence: N (engaged) always set.
fn expected_cmp(a: u64, b: u64) -> u64 {
    let nzcv = match dcp_oracle::cmp(a, b) {
        None => 0b1001,
        Some(Ordering::Less) => 0b1000,
        Some(Ordering::Equal) => 0b1110,
        Some(Ordering::Greater) => 0b1010,
    };
    nzcv << 28
}

fn check_pair(a: u64, b: u64) {
    assert_eq!(
        dcp(Op::Add, a, b),
        dcp_oracle::add(a, b, false),
        "{a:#018x} + {b:#018x}"
    );
    assert_eq!(
        dcp(Op::Sub, a, b),
        dcp_oracle::add(a, b, true),
        "{a:#018x} - {b:#018x}"
    );
    assert_eq!(
        dcp(Op::Cmp, a, b),
        expected_cmp(a, b),
        "cmp {a:#018x} {b:#018x}"
    );
}

// ----- targeted vectors ----------------------------------------------------

#[test]
fn every_special_pair_matches_the_oracle() {
    let s = dcp_oracle::specials();
    for &a in &s {
        for &b in &s {
            check_pair(a, b);
        }
    }
}

#[test]
fn dclassify_matches_the_oracle() {
    for a in dcp_oracle::specials() {
        assert_eq!(
            dcp(Op::Classify, a, 0),
            (dcp_oracle::classify(a) << 28) as u64,
            "{a:#018x}"
        );
    }
}

#[test]
fn oracle_matches_host_f64_on_the_special_table() {
    let s = dcp_oracle::specials();
    for &a in &s {
        for &b in &s {
            for sub in [false, true] {
                if let Some(host) = dcp_oracle::host_matches(a, b, sub) {
                    assert_eq!(dcp_oracle::add(a, b, sub), host, "{a:#x} {b:#x} {sub}");
                }
            }
        }
    }
}

// ----- interrupt injection -------------------------------------------------

/// SDK generic_save_state (PXMD, PYMD, REFD) / generic_restore_state (WXMD,
/// WYMD, WEFD), around a complete clobbering operation, inserted after
/// `point` instructions of `op`.
fn interrupted(op: Op, a: u64, b: u64, point: usize, isr: (Op, u64, u64)) -> (u64, u64) {
    use DcpOp::*;
    let seq = sequence(op, a, b);
    let mut d = DcpState::default();
    let mut last = 0;
    for (i, step) in seq.iter().enumerate() {
        if i == point {
            let xm = value(run(&mut d, Step(DcpInsn::p(Rxmd), 0)));
            let ym = value(run(&mut d, Step(DcpInsn::p(Rymd), 0)));
            let efd = value(run(&mut d, Step(DcpInsn::r(Refd), 0)));
            // The ISR's own operation sees a DCP in an arbitrary state; the
            // SDK wrappers check `engaged` (PCMP) and saved above.
            let isr_result = canned(&mut d, isr.0, isr.1, isr.2);
            assert_eq!(isr_result, dcp(isr.0, isr.1, isr.2), "ISR result");
            run(&mut d, Step(DcpInsn::r(Wxmd), xm));
            run(&mut d, Step(DcpInsn::r(Wymd), ym));
            run(&mut d, Step(DcpInsn::r(Wefd), efd));
        }
        last = value_or_zero(run(&mut d, *step));
    }
    (last, d.engaged() as u64)
}

fn check_interrupted(op: Op, a: u64, b: u64, isr: (Op, u64, u64)) {
    let clean = dcp(op, a, b);
    let len = sequence(op, a, b).len();
    // Point 0 = before the first instruction (engaged clear): the save is
    // skipped by the SDK, but saving anyway must also be harmless.
    for point in 0..len {
        let (r, engaged) = interrupted(op, a, b, point, isr);
        assert_eq!(
            r, clean,
            "{op:?}({a:#x}, {b:#x}) interrupted after {point} by {isr:?}"
        );
        assert_eq!(engaged, 0);
    }
}

#[test]
fn save_restore_between_every_instruction_preserves_results() {
    let s = dcp_oracle::specials();
    let isrs = [
        (Op::Sub, 0x3FF << 52, 0x7FF << 52),
        (Op::Add, 0xC00 << 52, 1 << 52 | 1),
        (Op::Cmp, 0x7FF8 << 48, 0),
        (Op::Classify, 1 << 63, 0),
    ];
    for (i, &a) in s.iter().enumerate() {
        for (j, &b) in s.iter().enumerate().step_by(3) {
            let isr = isrs[(i + j) % isrs.len()];
            for op in [Op::Add, Op::Sub, Op::Cmp, Op::Classify] {
                check_interrupted(op, a, b, isr);
            }
        }
    }
}

// ----- proptest ------------------------------------------------------------

fn exponent() -> impl Strategy<Value = u64> {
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
}

fn fraction() -> impl Strategy<Value = u64> {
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
}

fn operand() -> impl Strategy<Value = u64> {
    (any::<bool>(), exponent(), fraction()).prop_map(|(s, e, f)| (s as u64) << 63 | e << 52 | f)
}

/// Operand pairs biased to rounding and cancellation boundaries.
fn operand_pair() -> impl Strategy<Value = (u64, u64)> {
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
    fn oracle_matches_host_f64_where_policies_agree((a, b) in operand_pair(), sub in any::<bool>()) {
        if let Some(host) = dcp_oracle::host_matches(a, b, sub) {
            prop_assert_eq!(dcp_oracle::add(a, b, sub), host);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn interrupt_injection_preserves_results(
        (a, b) in operand_pair(),
        (c, e) in operand_pair(),
        op in 0..4usize,
        isr in 0..4usize,
    ) {
        let ops = [Op::Add, Op::Sub, Op::Cmp, Op::Classify];
        check_interrupted(ops[op], a, b, (ops[isr], c, e));
    }
}
