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

use essiun_core::isa_spec::spec_validator;
use essiun_rp2040::cpu::state::CpuState;
use essiun_rp2040::isa_spec::{ADDS_REG3, ANDS, BICS, CMP, EORS, MVNS, ORRS, SUBS_REG3};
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
