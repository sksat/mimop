//! Phase S-2 Step 4: three-way comparison bridge between
//! TOML fixtures, the Layer 1 [`InstructionSpec`], and the real
//! [`execute_one`] implementation (DESIGN.md §13.7 "三方比較").
//!
//! For each ADDS reg3 fixture case in `tests/fixtures/cpu/add.toml`:
//!
//! 1. **`impl ↔ spec`**: run `execute_one` on the pre-state, then
//!    evaluate every `ADDS_REG3.properties.check(&pre, &impl_post,
//!    &operands)`. A failure here means either the impl is wrong or
//!    the spec's property formula is wrong.
//!
//! 2. **`TOML ↔ spec`**: overlay the fixture's `expected` fields onto
//!    the pre-state to synthesize a "TOML-claimed post-state", then
//!    re-evaluate every property against `(&pre, &toml_post, &operands)`.
//!    A failure here means either the human-authored TOML expected is
//!    wrong or the spec is wrong.
//!
//! The third edge — `impl ↔ TOML` — is already covered by the
//! pre-existing `cpu_exec.rs` test suite (which compares `execute_one`
//! output against every TOML `expected` field). Taken together, the
//! two new checks here plus the existing `cpu_exec.rs` test form the
//! full triangle: if all three pass, the instruction's semantics are
//! triply-verified.
//!
//! ## Failure interpretation
//!
//! - Check 1 passes, check 2 fails → TOML has a typo/stale entry, OR
//!   the spec property is stricter than what TOML demands.
//! - Check 2 passes, check 1 fails → impl has a bug; the TOML is OK
//!   and the spec is OK.
//! - Both fail on the same property → spec property is wrong (both
//!   independent ground truths disagree with it).
//! - Both pass, but `cpu_exec.rs` `impl ↔ TOML` fails → impl disagrees
//!   with TOML on a field the spec doesn't constrain (e.g., a don't-
//!   care field the spec is silent about).
//!
//! ## Scope
//!
//! This PoC is intentionally narrow: only ADDS reg3 (Thumb-16 T1), only
//! the one case currently present in `add.toml` ("ADDS R0, R1, R2").
//! The goal is to prove the bridge works end-to-end. Extension to
//! other instructions/specs will follow when S-2 adds more specs.
//! The fixture-matching logic (`extract_adds_reg3_operands`) only
//! recognizes the `0001100_Rm_Rn_Rd` encoding and silently skips
//! other ADDS forms (imm3, imm8, SP-relative), so adding more
//! ADDS_REG3 TOML cases in the future will automatically pick them up.

use essiun_core::bus::MockBus;
use essiun_rp2040::cpu::execute::execute_one;
use essiun_rp2040::cpu::state::CpuState;
use essiun_rp2040::isa_spec::ADDS_REG3;
use essiun_testkit::cpu_fixture::{self, CpuTestCase, load_cpu_tests};

const BUS_BASE: u32 = 0x2000_0000;
const BUS_SIZE: usize = 0x4000;

// ---------------------------------------------------------------------------
// Operand extraction: TOML case → ADDS_REG3 operand vector
// ---------------------------------------------------------------------------

/// If `tc` is an ADDS Rd, Rn, Rm (Thumb-16 T1) case, return the operand
/// vector in the shape that `ADDS_REG3.properties` expects:
///
///   `[rd, rn, rm, init_rn, init_rm]` — matching
///   `soc/rp2040/src/isa_spec.rs::ADDS_REG3_OPERANDS`.
///
/// Returns `None` for any other ADDS form (imm3, imm8, SP-relative)
/// or any other instruction. Silent-skip so callers iterate every
/// case in `add.toml` without worrying about the filter.
fn extract_adds_reg3_operands(tc: &CpuTestCase) -> Option<Vec<u64>> {
    if tc.instruction.len() != 1 {
        return None;
    }
    let word = tc.instruction[0];
    // ADDS Rd, Rn, Rm encoding: 0001 100m mmNN Nddd
    // Fixed bits [15:9] = 0b0001100 → mask = 0xFE00, pattern = 0x1800.
    if (word & 0xFE00) != 0x1800 {
        return None;
    }
    let rd = (word & 0x7) as u64;
    let rn = ((word >> 3) & 0x7) as u64;
    let rm = ((word >> 6) & 0x7) as u64;
    let init_rn = fixture_reg(&tc.initial, rn as usize).unwrap_or(0) as u64;
    let init_rm = fixture_reg(&tc.initial, rm as usize).unwrap_or(0) as u64;
    Some(vec![rd, rn, rm, init_rn, init_rm])
}

/// Look up a fixture register by numeric index. Only r0-r7 are needed
/// for ADDS reg3 (the encoding's 3-bit fields cannot reach r8-r12).
fn fixture_reg(state: &cpu_fixture::CpuState, idx: usize) -> Option<u32> {
    match idx {
        0 => state.r0,
        1 => state.r1,
        2 => state.r2,
        3 => state.r3,
        4 => state.r4,
        5 => state.r5,
        6 => state.r6,
        7 => state.r7,
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// State construction helpers
// ---------------------------------------------------------------------------

/// Build a concrete `CpuState` from a TOML `initial` block. Sets PC,
/// SP, registers, and flags. Unspecified fields keep their defaults.
fn build_pre_state(tc: &CpuTestCase) -> (CpuState, MockBus) {
    let mut state = CpuState {
        reg: essiun_rp2040::cpu::state::Registers {
            sp_main: 0x2004_0000,
            ..Default::default()
        },
        ..Default::default()
    };
    let init = &tc.initial;
    // Low registers (ADDS reg3 uses r0-r7, higher registers are handled
    // for completeness so the same helper can serve future specs).
    if let Some(v) = init.r0 {
        state.reg.r[0] = v;
    }
    if let Some(v) = init.r1 {
        state.reg.r[1] = v;
    }
    if let Some(v) = init.r2 {
        state.reg.r[2] = v;
    }
    if let Some(v) = init.r3 {
        state.reg.r[3] = v;
    }
    if let Some(v) = init.r4 {
        state.reg.r[4] = v;
    }
    if let Some(v) = init.r5 {
        state.reg.r[5] = v;
    }
    if let Some(v) = init.r6 {
        state.reg.r[6] = v;
    }
    if let Some(v) = init.r7 {
        state.reg.r[7] = v;
    }
    if let Some(v) = init.sp {
        state.reg.sp_main = v;
    }
    if let Some(v) = init.lr {
        state.reg.lr = v;
    }
    if let Some(v) = init.pc {
        state.reg.pc = v;
    } else {
        state.reg.pc = BUS_BASE;
    }
    if let Some(ref f) = init.flags {
        if let Some(v) = f.n {
            state.reg.apsr.n = v;
        }
        if let Some(v) = f.z {
            state.reg.apsr.z = v;
        }
        if let Some(v) = f.c {
            state.reg.apsr.c = v;
        }
        if let Some(v) = f.v {
            state.reg.apsr.v = v;
        }
    }

    // Load instruction at PC.
    let mut bus = MockBus::new(BUS_BASE, BUS_SIZE);
    let pc = state.reg.pc;
    for (i, hw) in tc.instruction.iter().enumerate() {
        bus.load(pc + (i as u32) * 2, &hw.to_le_bytes());
    }

    (state, bus)
}

/// Overlay a TOML `expected` block onto `pre` to synthesize a
/// "TOML-claimed post-state". Fields not specified in `expected` keep
/// their pre-state values (semantically: "unchanged by the instruction").
///
/// This lets us evaluate the Layer 1 property check against the
/// human-authored ground truth without actually running `execute_one`,
/// catching cases where the TOML fixture contradicts the spec.
fn build_toml_post_state(pre: &CpuState, tc: &CpuTestCase) -> CpuState {
    let mut post = pre.clone();
    let exp = &tc.expected;
    if let Some(v) = exp.r0 {
        post.reg.r[0] = v;
    }
    if let Some(v) = exp.r1 {
        post.reg.r[1] = v;
    }
    if let Some(v) = exp.r2 {
        post.reg.r[2] = v;
    }
    if let Some(v) = exp.r3 {
        post.reg.r[3] = v;
    }
    if let Some(v) = exp.r4 {
        post.reg.r[4] = v;
    }
    if let Some(v) = exp.r5 {
        post.reg.r[5] = v;
    }
    if let Some(v) = exp.r6 {
        post.reg.r[6] = v;
    }
    if let Some(v) = exp.r7 {
        post.reg.r[7] = v;
    }
    if let Some(v) = exp.sp {
        post.reg.sp_main = v;
    }
    if let Some(v) = exp.lr {
        post.reg.lr = v;
    }
    if let Some(v) = exp.pc {
        post.reg.pc = v;
    }
    if let Some(ref f) = exp.flags {
        if let Some(v) = f.n {
            post.reg.apsr.n = v;
        }
        if let Some(v) = f.z {
            post.reg.apsr.z = v;
        }
        if let Some(v) = f.c {
            post.reg.apsr.c = v;
        }
        if let Some(v) = f.v {
            post.reg.apsr.v = v;
        }
    }
    post
}

// ---------------------------------------------------------------------------
// The three-way comparison test
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Structural drift guard for ADDS_REG3.operands layout
// ---------------------------------------------------------------------------

/// `extract_adds_reg3_operands` hardcodes the operand vector order
/// `[Rd, Rn, Rm, init_Rn, init_Rm]` by pushing values in that order. If
/// someone reorders `ADDS_REG3_OPERANDS` in `soc/rp2040/src/isa_spec.rs`
/// (or renames the encoded operands), the bridge test would silently
/// produce wrong-but-compiling operand vectors. This guard pins the
/// layout at test time so a rename surfaces as a clear failure in this
/// file rather than mysterious property mismatches downstream.
#[test]
fn adds_reg3_operand_layout_is_stable() {
    assert_eq!(
        ADDS_REG3.operands.len(),
        5,
        "ADDS_REG3 must have 5 operands (Rd, Rn, Rm, init_Rn, init_Rm)"
    );
    assert_eq!(ADDS_REG3.operands[0].name, "Rd");
    assert_eq!(ADDS_REG3.operands[1].name, "Rn");
    assert_eq!(ADDS_REG3.operands[2].name, "Rm");
    assert_eq!(ADDS_REG3.operands[3].name, "init_Rn");
    assert_eq!(ADDS_REG3.operands[4].name, "init_Rm");
}

// ---------------------------------------------------------------------------
// Negative regression: property check rejects a bad post-state
// ---------------------------------------------------------------------------

/// Standing negative test ensuring Check 2 (`TOML ↔ spec`) really fires
/// when a fixture's `expected` disagrees with the spec. Without this,
/// a regression that turned every `prop_*` into `Ok(())` would make the
/// three-way test silently pass forever.
///
/// We hand-build a `CpuTestCase` claiming `ADDS R0, R1, R2` with r1=100,
/// r2=200, but a blatantly wrong `expected.r0 = 999`. The spec's
/// `prop_result` must return `Err` for this case.
#[test]
fn property_check_rejects_bad_toml_expected() {
    use essiun_testkit::cpu_fixture as fixture;

    let tc = CpuTestCase {
        name: "synthetic bad ADDS R0, R1, R2".to_string(),
        description: String::new(),
        instruction: vec![0x1888],
        initial: fixture::CpuState {
            r1: Some(100),
            r2: Some(200),
            pc: Some(BUS_BASE),
            ..Default::default()
        },
        expected: fixture::CpuState {
            r0: Some(999), // ← wrong; correct value is 300
            pc: Some(BUS_BASE + 2),
            ..Default::default()
        },
    };

    let operands =
        extract_adds_reg3_operands(&tc).expect("synthetic case should match ADDS reg3 filter");
    let (pre_state, _bus) = build_pre_state(&tc);
    let bad_post = build_toml_post_state(&pre_state, &tc);

    // `prop_result` should reject the mismatch.
    let outcome = ADDS_REG3.properties[0]
        .check
        .eval(&pre_state, &bad_post, &operands);
    assert!(
        outcome.is_err(),
        "property[0] ('result == Rn + Rm') should fail on bad TOML expected, \
         but returned Ok — spec property may have been weakened"
    );
}

#[test]
fn three_way_adds_reg3_from_add_toml() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cpu/add.toml");
    let content = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e));
    let file = load_cpu_tests(&content)
        .unwrap_or_else(|e| panic!("failed to parse {}: {}", path.display(), e));

    let mut matched = 0;
    for tc in &file.test {
        let Some(operands) = extract_adds_reg3_operands(tc) else {
            continue;
        };
        matched += 1;

        let (pre_state, mut bus) = build_pre_state(tc);

        // ---- Check 1: impl ↔ spec ------------------------------------------
        // Run execute_one, then verify every Layer 1 property holds for
        // (pre, impl_post, operands).
        let mut impl_state = pre_state.clone();
        execute_one(&mut impl_state, &mut bus, &())
            .unwrap_or_else(|e| panic!("execute_one failed on case '{}': {:?}", tc.name, e));
        let impl_post = impl_state;
        for prop in ADDS_REG3.properties {
            prop.check
                .eval(&pre_state, &impl_post, &operands)
                .unwrap_or_else(|e| {
                    panic!(
                        "[Check 1: impl↔spec] property '{}' failed on case '{}': {} \
                     (operands={:?})",
                        prop.name, tc.name, e.message, operands
                    )
                });
        }

        // ---- Check 2: TOML ↔ spec ------------------------------------------
        // Synthesize a TOML-claimed post-state (pre overlaid with `expected`)
        // and verify the same properties hold without running execute_one.
        let toml_post = build_toml_post_state(&pre_state, tc);
        for prop in ADDS_REG3.properties {
            prop.check
                .eval(&pre_state, &toml_post, &operands)
                .unwrap_or_else(|e| {
                    panic!(
                        "[Check 2: TOML↔spec] property '{}' failed on case '{}': {} \
                     (operands={:?}) — the TOML `expected` values contradict \
                     the Layer 1 spec for this case",
                        prop.name, tc.name, e.message, operands
                    )
                });
        }
    }

    assert!(
        matched > 0,
        "no ADDS reg3 cases matched in add.toml — filter bug or missing fixture?"
    );
}
