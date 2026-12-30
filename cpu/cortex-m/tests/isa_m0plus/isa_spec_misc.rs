//! Phase S-2 Steps 18-20, 22 — Thumb-16 extend/reverse, system/hint,
//! high-register operations, and Thumb-2 memory/instruction barriers.

use crate::common::*;

// Phase S-2 Step 18 — Thumb-16 Extend / Reverse
// ---------------------------------------------------------------------------

#[test]
fn sxth_spec_validates() {
    let errors = spec_validator::validate(&SXTH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn sxth_runner_256_cases() {
    run_with(&SXTH, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("SXTH should pass 256 random iterations");
}

#[test]
fn sxtb_spec_validates() {
    let errors = spec_validator::validate(&SXTB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn sxtb_runner_256_cases() {
    run_with(&SXTB, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("SXTB should pass 256 random iterations");
}

#[test]
fn uxth_spec_validates() {
    let errors = spec_validator::validate(&UXTH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn uxth_runner_256_cases() {
    run_with(&UXTH, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("UXTH should pass 256 random iterations");
}

#[test]
fn uxtb_spec_validates() {
    let errors = spec_validator::validate(&UXTB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn uxtb_runner_256_cases() {
    run_with(&UXTB, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("UXTB should pass 256 random iterations");
}

#[test]
fn rev_spec_validates() {
    let errors = spec_validator::validate(&REV);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rev_runner_256_cases() {
    run_with(&REV, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("REV should pass 256 random iterations");
}

#[test]
fn rev16_spec_validates() {
    let errors = spec_validator::validate(&REV16);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn rev16_runner_256_cases() {
    run_with(&REV16, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("REV16 should pass 256 random iterations");
}

#[test]
fn revsh_spec_validates() {
    let errors = spec_validator::validate(&REVSH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn revsh_runner_256_cases() {
    run_with(&REVSH, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("REVSH should pass 256 random iterations");
}

/// Deterministic boundary check: SXTH on 0x8000 (most negative i16)
/// must sign-extend to 0xFFFF_8000.
#[test]
fn sxth_boundary_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // SXTH r3, r2 → 0xB200 | (2 << 3) | 3 = 0xB213
    let word: u16 = 0xB200 | (2 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[2] = 0xDEAD_8000; // upper bits should be discarded
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[3], 0xFFFF_8000);
    assert_eq!(state.reg.r[2], 0xDEAD_8000, "Rm unchanged");
}

/// Deterministic REV on a known pattern.
#[test]
fn rev_pattern_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // REV r3, r2 → 0xBA00 | (2 << 3) | 3 = 0xBA13
    let word: u16 = 0xBA00 | (2 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[2] = 0x1122_3344;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[3], 0x4433_2211);
}

/// Deterministic REVSH: 0x0080 -> swap to 0x8000 -> sign-extend to
/// 0xFFFF_8000.
#[test]
fn revsh_signed_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // REVSH r3, r2 → 0xBAC0 | (2 << 3) | 3 = 0xBAD3
    let word: u16 = 0xBAC0 | (2 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[2] = 0xAAAA_0080;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[3], 0xFFFF_8000);
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 19 — Thumb-16 System / Hint
// ---------------------------------------------------------------------------

#[test]
fn nop_spec_validates() {
    let errors = spec_validator::validate(&NOP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn nop_runner_passes() {
    // 256 random samples — P(missing any of the 2^3 = 8 polarity combos)
    // is ~(7/8)^256 ≈ 1e-14 per combo, so all 8 are essentially
    // guaranteed to be hit at least once. Same argument applies to
    // every WFE/SEV/CPS/YIELD spec below.
    run_with(&NOP, RunConfig { cases: 256 }, init_rp2040_state).expect("NOP runner must pass");
}

#[test]
fn yield_spec_validates() {
    let errors = spec_validator::validate(&YIELD);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn yield_runner_passes() {
    run_with(&YIELD, RunConfig { cases: 256 }, init_rp2040_state).expect("YIELD runner must pass");
}

#[test]
fn wfe_spec_validates() {
    let errors = spec_validator::validate(&WFE);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn wfe_runner_passes() {
    run_with(&WFE, RunConfig { cases: 256 }, init_rp2040_state).expect("WFE runner must pass");
}

// WFI suspension is a SoC scheduling effect; the instruction-level spec
// runner does not observe sleep or wake ticks.

#[test]
fn sev_spec_validates() {
    let errors = spec_validator::validate(&SEV);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn sev_runner_passes() {
    run_with(&SEV, RunConfig { cases: 256 }, init_rp2040_state).expect("SEV runner must pass");
}

#[test]
fn cpsie_spec_validates() {
    let errors = spec_validator::validate(&CPSIE);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn cpsie_runner_passes() {
    run_with(&CPSIE, RunConfig { cases: 256 }, init_rp2040_state).expect("CPSIE runner must pass");
}

#[test]
fn cpsid_spec_validates() {
    let errors = spec_validator::validate(&CPSID);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn cpsid_runner_passes() {
    run_with(&CPSID, RunConfig { cases: 256 }, init_rp2040_state).expect("CPSID runner must pass");
}

// BKPT spec deferred — see system_hint.rs header for rationale.
// Re-add alongside debug-exception support.

/// Deterministic NOP: arbitrary register and flag state must be
/// preserved verbatim except for PC.
#[test]
fn nop_preserves_arbitrary_state() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    bus.write16(&(), RUNNER_RAM_BASE, 0xBF00).unwrap();
    let mut state = init_rp2040_state();
    for (i, r) in state.reg.r.iter_mut().enumerate() {
        *r = 0xCAFE_0000 + i as u32;
    }
    state.reg.apsr.n = true;
    state.reg.apsr.z = false;
    state.reg.apsr.c = true;
    state.reg.apsr.v = false;
    let pre = state.clone();
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r, pre.reg.r, "GPRs unchanged");
    assert_eq!(state.reg.apsr.n, pre.reg.apsr.n);
    assert_eq!(state.reg.apsr.z, pre.reg.apsr.z);
    assert_eq!(state.reg.apsr.c, pre.reg.apsr.c);
    assert_eq!(state.reg.apsr.v, pre.reg.apsr.v);
    assert_eq!(state.reg.pc, RUNNER_RAM_BASE + 2, "PC advanced by 2");
}

/// CPSID then CPSIE round-trip: PRIMASK toggles correctly.
#[test]
fn cpsid_then_cpsie_toggles_primask() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    bus.write16(&(), RUNNER_RAM_BASE, 0xB672).unwrap(); // CPSID
    bus.write16(&(), RUNNER_RAM_BASE + 2, 0xB662).unwrap(); // CPSIE
    let mut state = init_rp2040_state();
    state.primask = false;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert!(state.primask, "CPSID must set PRIMASK");
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert!(!state.primask, "CPSIE must clear PRIMASK");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 20 — Thumb-16 High register operations
// ---------------------------------------------------------------------------

#[test]
fn add_reg_high_spec_validates() {
    let errors = spec_validator::validate(&ADD_REG_HIGH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn add_reg_high_runner_256_cases() {
    run_with(&ADD_REG_HIGH, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ADD_REG_HIGH should pass 256 random iterations");
}

#[test]
fn cmp_reg_high_spec_validates() {
    let errors = spec_validator::validate(&CMP_REG_HIGH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn cmp_reg_high_runner_256_cases() {
    run_with(&CMP_REG_HIGH, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("CMP_REG_HIGH should pass 256 random iterations");
}

#[test]
fn mov_reg_high_spec_validates() {
    let errors = spec_validator::validate(&MOV_REG_HIGH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn mov_reg_high_runner_256_cases() {
    run_with(&MOV_REG_HIGH, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("MOV_REG_HIGH should pass 256 random iterations");
}

/// Deterministic ADD high using r10 (high register): r10 + r2.
#[test]
fn add_reg_high_uses_r10_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // ADD r10, r2 → 0x4400 | (D=1<<7) | (Rm=2<<3) | Rd_low=2 = 0x4492
    let word: u16 = 0x4400 | (1 << 7) | (2 << 3) | 2;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[10] = 0x1000_0000;
    state.reg.r[2] = 0x0000_0042;
    state.reg.apsr.n = true;
    state.reg.apsr.v = true;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[10], 0x1000_0042);
    assert_eq!(state.reg.r[2], 0x0000_0042, "Rm unchanged");
    assert!(state.reg.apsr.n, "ADD high must not touch flags");
    assert!(state.reg.apsr.v);
    assert_eq!(state.reg.pc, RUNNER_RAM_BASE + 2);
}

/// Deterministic MOV high copying r5 into r12.
#[test]
fn mov_reg_high_low_to_high_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // MOV r12, r5 → 0x4600 | (D=1<<7) | (Rm=5<<3) | Rd_low=4 = 0x46AC
    let word: u16 = 0x4600 | (1 << 7) | (5 << 3) | 4;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[5] = 0xDEAD_BEEF;
    state.reg.r[12] = 0;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[12], 0xDEAD_BEEF);
    assert_eq!(state.reg.r[5], 0xDEAD_BEEF, "Rm unchanged");
}

/// Deterministic CMP high: zero result sets Z and C, clears N and V.
#[test]
fn cmp_reg_high_equal_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // CMP r10, r10 → 0x4500 | (D=1<<7) | (Rm=10<<3) | Rd_low=2 = 0x4552
    let word: u16 = 0x4500 | (1 << 7) | (10 << 3) | 2;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[10] = 0x1234_5678;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert!(!state.reg.apsr.n);
    assert!(state.reg.apsr.z, "equal CMP sets Z");
    assert!(state.reg.apsr.c, "equal CMP sets C (no borrow)");
    assert!(!state.reg.apsr.v);
    assert_eq!(state.reg.r[10], 0x1234_5678, "Rn unchanged");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 22 — Thumb-2 memory / instruction barriers
// ---------------------------------------------------------------------------

#[test]
fn dsb_spec_validates() {
    let errors = spec_validator::validate(&DSB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn dsb_runner_256_cases() {
    run_with(&DSB, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("DSB should pass 256 random iterations");
}

#[test]
fn dmb_spec_validates() {
    let errors = spec_validator::validate(&DMB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn dmb_runner_256_cases() {
    run_with(&DMB, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("DMB should pass 256 random iterations");
}

#[test]
fn isb_spec_validates() {
    let errors = spec_validator::validate(&ISB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn isb_runner_256_cases() {
    run_with(&ISB, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ISB should pass 256 random iterations");
}

/// Deterministic barrier: every register, APSR flag, and system
/// field is pre-set to a non-default value, then each barrier must
/// preserve them all. Covers the `false → false` trivially-passes
/// blind spot in the random runner (which uses `init_rp2040_state()`
/// where APSR/system fields default to false).
#[test]
fn barriers_preserve_all_flags_and_regs() {
    for (name, word) in [
        ("DSB", 0x8F4F_F3BFu32),
        ("DMB", 0x8F5F_F3BFu32),
        ("ISB", 0x8F6F_F3BFu32),
    ] {
        let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
        bus.write32(&(), RUNNER_RAM_BASE, word).unwrap();
        let mut state = init_rp2040_state();
        for (i, r) in state.reg.r.iter_mut().enumerate() {
            *r = 0xC0DE_0000 + i as u32;
        }
        state.reg.lr = 0xFEED_FACE;
        state.reg.apsr.n = true;
        state.reg.apsr.z = true;
        state.reg.apsr.c = true;
        state.reg.apsr.v = true;
        state.set_request(crate::CoreState::WFE_REQUEST);
        state.set_request(crate::CoreState::SEV_REQUEST);
        state.primask = true;
        let pre_r = state.reg.r;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.reg.r, pre_r, "{name} must not modify GPRs");
        assert_eq!(state.reg.lr, 0xFEED_FACE, "{name} must not modify LR");
        assert!(state.reg.apsr.n, "{name} must preserve N=true");
        assert!(state.reg.apsr.z, "{name} must preserve Z=true");
        assert!(state.reg.apsr.c, "{name} must preserve C=true");
        assert!(state.reg.apsr.v, "{name} must preserve V=true");
        assert!(
            state.has_request(crate::CoreState::WFE_REQUEST),
            "{name} must preserve wfe_requested"
        );
        assert!(
            state.has_request(crate::CoreState::SEV_REQUEST),
            "{name} must preserve sev_requested"
        );
        assert!(state.primask, "{name} must preserve PRIMASK");
        assert_eq!(state.reg.pc, RUNNER_RAM_BASE + 4, "{name} PC += 4");
    }
}

// ---------------------------------------------------------------------------
