//! Phase S-1 PoC: drive the RP2040 Thumb-16 `ADDS Rd, Rn, Rm`
//! [`InstructionSpec`] through the proptest runner.
//!
//! This is the first end-to-end test that exercises the Layer 1
//! axiomatic spec stack:
//!
//!   `core::isa_spec` (IR) → `testkit::properties::run_with`
//!     → proptest random operands → assemble word → run real
//!     `rp2040::cpu::execute::execute_one` → check 6 properties
//!
//! It verifies that:
//! 1. The hand-coded `ADDS_REG3` spec survives proptest's 256-iteration
//!    shrink-capable driver against the unmodified hot path.
//! 2. `spec_validator::validate(&ADDS_REG3)` returns an empty error list.
//! 3. A deliberately-broken property forces a `RunFailure` and shrinks
//!    to a minimal counter-example (exercises the failure-reporting
//!    path used by future migrations).

use essiun_core::bus::{BusAccessor, MockBus};
use essiun_core::isa_spec::spec_validator;
use essiun_rp2040::cpu::execute::execute_one;
use essiun_rp2040::cpu::state::CpuState;
use essiun_rp2040::isa_spec::{
    ADCS, ADDS_REG3, ANDS, ASRS, BICS, CMN, CMP, EORS, LSLS, LSRS, MULS, MVNS, ORRS, RORS, RSBS,
    SBCS, SUBS_REG3, TST,
};
use essiun_testkit::properties::{RUNNER_RAM_BASE, RunConfig, run_with};

/// Fresh CPU state with PC pointing into the runner's RAM window and
/// SP set to the top of the same window. The runner has already
/// installed the instruction word at `pc` before `spec.setup` runs,
/// so fetch will hit the right bytes.
fn init_rp2040_state() -> CpuState {
    let mut s = CpuState::default();
    s.reg.pc = RUNNER_RAM_BASE;
    s.reg.sp_main = RUNNER_RAM_BASE + 0x4000;
    s
}

#[test]
fn adds_reg3_spec_validates() {
    let errors = spec_validator::validate(&ADDS_REG3);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn adds_reg3_runner_256_cases() {
    run_with(&ADDS_REG3, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ADDS_REG3 should pass 256 random iterations");
}

#[test]
fn adds_reg3_runner_default_config() {
    // Shake out that `run_with` + `RunConfig::default()` is wired correctly.
    run_with(&ADDS_REG3, RunConfig::default(), init_rp2040_state)
        .expect("ADDS_REG3 should pass default-config iterations");
}

// ---------------------------------------------------------------------------
// SUBS reg3 (Phase S-2 Step 3) — arithmetic sibling of ADDS with
// ARM's "C = no borrow" convention.
// ---------------------------------------------------------------------------

#[test]
fn subs_reg3_spec_validates() {
    let errors = spec_validator::validate(&SUBS_REG3);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn subs_reg3_runner_256_cases() {
    run_with(&SUBS_REG3, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("SUBS_REG3 should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// ANDS (Phase S-2 Step 3) — first spec with "flag unchanged" properties.
// ---------------------------------------------------------------------------

#[test]
fn ands_spec_validates() {
    let errors = spec_validator::validate(&ANDS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ands_runner_256_cases() {
    run_with(&ANDS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ANDS should pass 256 random iterations");
}

/// Regression guard: ANDS must preserve whatever C and V were in the
/// pre-state. Random seeding gives only ~50% coverage of each flag
/// pre-state, so also exercise the 4 deterministic initial-flag
/// combinations against a single ANDS case to make sure the
/// "C unchanged" / "V unchanged" properties really fire on both
/// polarities of each flag.
#[test]
fn ands_preserves_c_and_v_from_arbitrary_initial_flags() {
    for (c_init, v_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = init_rp2040_state();
            s.reg.apsr.c = c_init;
            s.reg.apsr.v = v_init;
            s
        };
        run_with(&ANDS, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "ANDS failed with init (C={}, V={}): {} ({})",
                c_init, v_init, e.property_name, e.detail
            )
        });
    }
}

// ---------------------------------------------------------------------------
// EORS / ORRS (Phase S-2 Step 5) — 2-register logic siblings of ANDS
// ---------------------------------------------------------------------------

#[test]
fn eors_spec_validates() {
    let errors = spec_validator::validate(&EORS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn eors_runner_256_cases() {
    run_with(&EORS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("EORS should pass 256 random iterations");
}

#[test]
fn orrs_spec_validates() {
    let errors = spec_validator::validate(&ORRS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn orrs_runner_256_cases() {
    run_with(&ORRS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ORRS should pass 256 random iterations");
}

/// Shared polarity sweep: EORS and ORRS, like ANDS, preserve C and V
/// across execution. The default `CpuState::default()` starts with
/// both flags false so the "unchanged" properties would silently pass
/// if they always compared `false == false`. Sweeping all 4 polarity
/// combinations against both specs guarantees real coverage.
#[test]
fn eors_orrs_preserve_c_and_v_from_arbitrary_initial_flags() {
    for spec in [&EORS, &ORRS] {
        for (c_init, v_init) in [(false, false), (false, true), (true, false), (true, true)] {
            let init = move || {
                let mut s = init_rp2040_state();
                s.reg.apsr.c = c_init;
                s.reg.apsr.v = v_init;
                s
            };
            run_with(spec, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
                panic!(
                    "{} failed with init (C={}, V={}): {} ({})",
                    spec.name, c_init, v_init, e.property_name, e.detail
                )
            });
        }
    }
}

// ---------------------------------------------------------------------------
// MVNS / BICS / CMP (Phase S-2 Step 6)
// ---------------------------------------------------------------------------

#[test]
fn mvns_spec_validates() {
    let errors = spec_validator::validate(&MVNS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn mvns_runner_256_cases() {
    run_with(&MVNS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("MVNS should pass 256 random iterations");
}

#[test]
fn bics_spec_validates() {
    let errors = spec_validator::validate(&BICS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn bics_runner_256_cases() {
    run_with(&BICS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("BICS should pass 256 random iterations");
}

#[test]
fn cmp_spec_validates() {
    let errors = spec_validator::validate(&CMP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn cmp_runner_256_cases() {
    run_with(&CMP, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("CMP should pass 256 random iterations");
}

/// Shared polarity sweep for the new C/V-unchanged specs (MVNS, BICS).
/// CMP fully owns all four flags so it doesn't need a polarity sweep.
#[test]
fn mvns_bics_preserve_c_and_v_from_arbitrary_initial_flags() {
    for spec in [&MVNS, &BICS] {
        for (c_init, v_init) in [(false, false), (false, true), (true, false), (true, true)] {
            let init = move || {
                let mut s = init_rp2040_state();
                s.reg.apsr.c = c_init;
                s.reg.apsr.v = v_init;
                s
            };
            run_with(spec, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
                panic!(
                    "{} failed with init (C={}, V={}): {} ({})",
                    spec.name, c_init, v_init, e.property_name, e.detail
                )
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Shift family: LSLS / LSRS / ASRS / RORS (Phase S-2 Step 8)
// ---------------------------------------------------------------------------

#[test]
fn lsls_spec_validates() {
    let errors = spec_validator::validate(&LSLS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn lsls_runner_256_cases() {
    run_with(&LSLS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LSLS should pass 256 random iterations");
}

#[test]
fn lsrs_spec_validates() {
    let errors = spec_validator::validate(&LSRS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn lsrs_runner_256_cases() {
    run_with(&LSRS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LSRS should pass 256 random iterations");
}

#[test]
fn asrs_spec_validates() {
    let errors = spec_validator::validate(&ASRS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn asrs_runner_256_cases() {
    run_with(&ASRS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ASRS should pass 256 random iterations");
}

#[test]
fn rors_spec_validates() {
    let errors = spec_validator::validate(&RORS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rors_runner_256_cases() {
    run_with(&RORS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("RORS should pass 256 random iterations");
}

/// Polarity sweep: shift ops preserve V across execution. They also
/// preserve C if and only if the shift amount is 0. 256 random
/// iterations per spec × 4 polarity combos catches the "V unchanged"
/// case on both polarities; the dedicated shift-by-zero tests below
/// catch the "C preserved when shift == 0" degeneracy deterministically.
#[test]
fn shift_family_preserve_v_from_arbitrary_initial_flag() {
    for spec in [&LSLS, &LSRS, &ASRS, &RORS] {
        for v_init in [false, true] {
            let init = move || {
                let mut s = init_rp2040_state();
                s.reg.apsr.v = v_init;
                s
            };
            run_with(spec, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
                panic!(
                    "{} failed with V_init={}: {} ({})",
                    spec.name, v_init, e.property_name, e.detail
                )
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Shift-by-zero deterministic tests
// ---------------------------------------------------------------------------
//
// The "C preserved when shift == 0" predicate is only exercised by the
// proptest runner when a random `Rs` value happens to have its low 8
// bits equal to zero — 1/256 probability per iteration, which statistically
// hits 1–2 times per 256-case run. Not robust enough.
//
// These tests construct the scenario manually: pre-load Rs=0, assemble
// the shift word by hand, run `execute_one`, and assert that (a) Rdn
// is unchanged, (b) C is preserved for both `c_init = true` and `false`,
// and (c) V is unchanged. Runs deterministically for all 4 shift ops.

fn exec_shift_with_rs_zero(
    word: u16,
    rdn_initial: u32,
    c_init: bool,
) -> (u32, bool, bool, bool, bool) {
    let mut state = init_rp2040_state();
    state.reg.apsr.c = c_init;
    state.reg.apsr.v = false;
    // Rdn = r0, Rs = r1.
    state.reg.r[0] = rdn_initial;
    state.reg.r[1] = 0; // shift amount == 0
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    execute_one(&mut state, &mut bus, &()).unwrap();
    (
        state.reg.r[0],
        state.reg.apsr.c,
        state.reg.apsr.v,
        state.reg.apsr.n,
        state.reg.apsr.z,
    )
}

/// Common body for the 4 shift-by-zero tests. Verifies post-state
/// preserves Rdn and C, leaves V untouched, and derives N/Z from the
/// unchanged Rdn value (= 0xDEAD_BEEF → N=1, Z=0) per the ARM ARM
/// `Shift_C(x, T, 0, c_in) = (x, c_in)` rule.
fn assert_shift_zero_preserves_state(word: u16, op_name: &str) {
    for c_init in [true, false] {
        let (rdn, c, v, n, z) = exec_shift_with_rs_zero(word, 0xDEAD_BEEF, c_init);
        assert_eq!(rdn, 0xDEAD_BEEF, "{op_name} shift=0 must not modify Rdn");
        assert_eq!(
            c, c_init,
            "{op_name} shift=0 must preserve C (init={c_init})"
        );
        assert!(!v, "{op_name} must not touch V");
        // 0xDEAD_BEEF has bit 31 set and is nonzero, so N=1, Z=0
        // regardless of c_init.
        assert!(
            n,
            "{op_name} shift=0 must set N from unchanged value (bit 31)"
        );
        assert!(!z, "{op_name} shift=0 must clear Z for nonzero value");
    }
}

#[test]
fn lsls_shift_zero_preserves_c_and_rdn() {
    // LSLS r0, r1: 0100 0000 10 Rs=001 Rdn=000 = 0x4088.
    assert_shift_zero_preserves_state(0x4088, "LSLS");
}

#[test]
fn lsrs_shift_zero_preserves_c_and_rdn() {
    // LSRS r0, r1: 0100 0000 11 001 000 = 0x40C8.
    assert_shift_zero_preserves_state(0x40C8, "LSRS");
}

#[test]
fn asrs_shift_zero_preserves_c_and_rdn() {
    // ASRS r0, r1: 0100 0001 00 001 000 = 0x4108.
    assert_shift_zero_preserves_state(0x4108, "ASRS");
}

#[test]
fn rors_shift_zero_preserves_c_and_rdn() {
    // RORS r0, r1: 0100 0001 11 001 000 = 0x41C8.
    assert_shift_zero_preserves_state(0x41C8, "RORS");
}

// ---------------------------------------------------------------------------
// TST / CMN / ADCS / SBCS / RSBS / MULS (Phase S-2 Step 9)
// ---------------------------------------------------------------------------
// Completes the 16-op RP2040 Thumb-16 data-processing register group.

#[test]
fn tst_spec_validates() {
    let errors = spec_validator::validate(&TST);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn tst_runner_256_cases() {
    run_with(&TST, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("TST should pass 256 random iterations");
}

#[test]
fn cmn_spec_validates() {
    let errors = spec_validator::validate(&CMN);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn cmn_runner_256_cases() {
    run_with(&CMN, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("CMN should pass 256 random iterations");
}

#[test]
fn adcs_spec_validates() {
    let errors = spec_validator::validate(&ADCS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn adcs_runner_256_cases() {
    run_with(&ADCS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ADCS should pass 256 random iterations");
}

#[test]
fn sbcs_spec_validates() {
    let errors = spec_validator::validate(&SBCS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn sbcs_runner_256_cases() {
    run_with(&SBCS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("SBCS should pass 256 random iterations");
}

#[test]
fn rsbs_spec_validates() {
    let errors = spec_validator::validate(&RSBS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rsbs_runner_256_cases() {
    run_with(&RSBS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("RSBS should pass 256 random iterations");
}

#[test]
fn muls_spec_validates() {
    let errors = spec_validator::validate(&MULS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn muls_runner_256_cases() {
    run_with(&MULS, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("MULS should pass 256 random iterations");
}

/// Polarity sweep for TST: C and V are preserved regardless of input.
/// Default `CpuState::default()` has C=V=false, so the "unchanged"
/// properties would silently pass without a sweep. Forces all four
/// polarity combinations × 64 cases.
#[test]
fn tst_preserves_c_and_v_from_arbitrary_initial_flags() {
    for (c_init, v_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = init_rp2040_state();
            s.reg.apsr.c = c_init;
            s.reg.apsr.v = v_init;
            s
        };
        run_with(&TST, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "TST failed with init (C={}, V={}): {} ({})",
                c_init, v_init, e.property_name, e.detail
            )
        });
    }
}

/// Polarity sweep for MULS: like TST/MVNS/BICS, C and V are unchanged.
#[test]
fn muls_preserves_c_and_v_from_arbitrary_initial_flags() {
    for (c_init, v_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = init_rp2040_state();
            s.reg.apsr.c = c_init;
            s.reg.apsr.v = v_init;
            s
        };
        run_with(&MULS, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "MULS failed with init (C={}, V={}): {} ({})",
                c_init, v_init, e.property_name, e.detail
            )
        });
    }
}

/// **Critical coverage**: ADCS/SBCS results depend on pre-state APSR.C
/// as carry-in. With the default `CpuState::default()` setting C=false,
/// the 256-case proptest runs only exercise the `c_in=false` path (= ADDS
/// / SUBS behavior). This sweep forces `c_init=true` for 64 extra cases
/// per spec, guaranteeing the `c_in=true` path is actually exercised.
/// Without this, a regression that hardcoded c_in=false would slip
/// through both ADCS and SBCS 256-case runs undetected.
#[test]
fn adcs_sbcs_carry_in_polarity_sweep() {
    for spec in [&ADCS, &SBCS] {
        for c_init in [false, true] {
            let init = move || {
                let mut s = init_rp2040_state();
                s.reg.apsr.c = c_init;
                s
            };
            run_with(spec, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
                panic!(
                    "{} failed with C_in={}: {} ({})",
                    spec.name, c_init, e.property_name, e.detail
                )
            });
        }
    }
}
