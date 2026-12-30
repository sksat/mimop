//! Phase S-2 Steps 10-11 — Thumb-16 shift (immediate) and add/sub/mov/cmp
//! immediate-form spec drivers.

mod common;
use common::*;

// Phase S-2 Step 10 — Thumb-16 shift (immediate) and add/sub (imm3)
// ---------------------------------------------------------------------------
//
// LSLS/LSRS/ASRS Rd, Rm, #imm5 + ADDS/SUBS Rd, Rn, #imm3 round out the
// Thumb-16 encoding groups that sit *before* the data-processing
// register group (which Step 9 closed out at 16/16). These are the
// first Layer 1 specs with an **Immediate operand embedded in the
// encoded instruction word** — exercising a code path in the runner's
// `assemble_instruction_word` that every previous spec used only for
// register operands.
//
// Key new shape: **imm5 shift with special-case encoding** — for LSRS
// and ASRS, the immediate value `0` actually means "shift by 32" (ARM
// ARM A8.8.64/A8.8.12). The spec property resolves this in Rust via
// an `if imm5 == 0 { 32 } else { imm5 }` ladder; the `bv::lsr_c_u32`
// and `bv::asr_c_u32` helpers then return `Some(bit31_or_sign)` for
// the carry-out. LSLS keeps the plain register-form semantics: imm5=0
// leaves C unchanged (MOVS-equivalent), imm5>0 computes the carry from
// bit `32 - imm5`.

#[test]
fn lsls_imm5_spec_validates() {
    let errors = spec_validator::validate(&LSLS_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn lsls_imm5_runner_256_cases() {
    run_with(&LSLS_IMM5, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LSLS_IMM5 should pass 256 random iterations");
}

#[test]
fn lsrs_imm5_spec_validates() {
    let errors = spec_validator::validate(&LSRS_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn lsrs_imm5_runner_256_cases() {
    run_with(&LSRS_IMM5, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LSRS_IMM5 should pass 256 random iterations");
}

#[test]
fn asrs_imm5_spec_validates() {
    let errors = spec_validator::validate(&ASRS_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn asrs_imm5_runner_256_cases() {
    run_with(&ASRS_IMM5, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ASRS_IMM5 should pass 256 random iterations");
}

#[test]
fn adds_imm3_spec_validates() {
    let errors = spec_validator::validate(&ADDS_IMM3);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn adds_imm3_runner_256_cases() {
    run_with(&ADDS_IMM3, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ADDS_IMM3 should pass 256 random iterations");
}

#[test]
fn subs_imm3_spec_validates() {
    let errors = spec_validator::validate(&SUBS_IMM3);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn subs_imm3_runner_256_cases() {
    run_with(&SUBS_IMM3, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("SUBS_IMM3 should pass 256 random iterations");
}

/// **Critical coverage**: LSLS imm5 with `imm5 == 0` preserves APSR.C
/// (ARM ARM "MOV with no shift" case). 256 random cases draw imm5
/// uniformly from `[0..=31]`, so ~1/32 iterations hit imm5=0 — thin
/// but present. This sweep seeds C=true explicitly and reruns 64 cases
/// so the "C preserved when imm5=0" path is observed with both C
/// polarities. Without this, a regression that cleared C on every
/// LSLS imm5 run would slip through the default-C=false 256-case run
/// except on the ~8 iterations where imm5=0 *and* Rm happens to flip
/// C from false to false (trivially pass).
#[test]
fn lsls_imm5_preserves_c_with_c_set() {
    for c_init in [false, true] {
        let init = move || {
            let mut s = init_rp2040_state();
            s.reg.apsr.c = c_init;
            s
        };
        run_with(&LSLS_IMM5, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "LSLS_IMM5 failed with C_init={}: {} ({})",
                c_init, e.property_name, e.detail
            )
        });
    }
}

/// Polarity sweep for LSLS/LSRS/ASRS imm5: V is **unchanged** across
/// all shift variants. Default V=false, so a regression that set V on
/// every shift would pass the "V unchanged" property trivially if both
/// pre and post default to false. Seed V=true and verify the imm5
/// shift specs still pass for 64 cases each.
#[test]
fn shift_imm5_preserves_v_with_v_set() {
    for spec in [&LSLS_IMM5, &LSRS_IMM5, &ASRS_IMM5] {
        let init = || {
            let mut s = init_rp2040_state();
            s.reg.apsr.v = true;
            s
        };
        run_with(spec, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "{} failed with V_init=true: {} ({})",
                spec.name, e.property_name, e.detail
            )
        });
    }
}

/// Deterministic coverage of the `imm5 == 0 → shift-by-32` special
/// case for LSRS and ASRS. With imm5 drawn uniformly from `[0..=31]`,
/// only ~1/32 of 256 random iterations hit imm5=0; the shift-by-32
/// semantics (result=0 for LSRS, sign-extended for ASRS, C=bit31 or
/// sign) is verified indirectly by the property chain. This test
/// drives the runner's word-assembly + execute path directly with
/// imm5=0 and Rm=0x8000_0001 / 0x7FFF_FFFE (both sign polarities) to
/// make the special case impossible to miss.
#[test]
fn lsrs_asrs_imm5_shift_by_32_deterministic() {
    // Not via run_with — assemble the word by hand and call
    // execute_one directly. This keeps the test independent of the
    // runner's random sampling and exercises the execute path the
    // same way the runner does for imm5=0.
    for (lsrs_expected_c, rm_value) in [
        (true, 0x8000_0001_u32),  // bit 31 = 1
        (false, 0x7FFF_FFFE_u32), // bit 31 = 0
    ] {
        // LSRS Rd, Rm, #0 → shift by 32 → result = 0, C = bit31(Rm).
        let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
        // Encoding: 0000_1_imm5_Rm_Rd = 0x0800 | (0 << 6) | (1 << 3) | 2
        //   → Rd = r2, Rm = r1, imm5 = 0
        let word: u16 = 0x0800 | (1 << 3) | 2;
        bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
        let mut state = init_rp2040_state();
        state.reg.r[1] = rm_value;
        // Start with C at the opposite polarity to prove the spec
        // overwrites it (rather than passively matching default).
        state.reg.apsr.c = !lsrs_expected_c;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.reg.r[2], 0, "LSRS #0 result must be 0 (shift-by-32)");
        assert_eq!(
            state.reg.apsr.c, lsrs_expected_c,
            "LSRS #0 C must equal bit31(Rm) for Rm={:#010X}",
            rm_value
        );
        assert!(state.reg.apsr.z, "LSRS #0 Z must be true (result==0)");
        assert!(!state.reg.apsr.n, "LSRS #0 N must be false (result==0)");
    }

    for (sign_bit_set, rm_value, expected_result) in [
        (true, 0x8000_0001_u32, 0xFFFF_FFFF_u32), // negative → all-ones
        (false, 0x7FFF_FFFE_u32, 0x0000_0000_u32), // positive → zero
    ] {
        // ASRS Rd, Rm, #0 → shift by 32 → result = sign_extend, C = bit31.
        let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
        // Encoding: 0001_0_imm5_Rm_Rd = 0x1000 | (0 << 6) | (1 << 3) | 2
        let word: u16 = 0x1000 | (1 << 3) | 2;
        bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
        let mut state = init_rp2040_state();
        state.reg.r[1] = rm_value;
        state.reg.apsr.c = !sign_bit_set; // opposite polarity
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(
            state.reg.r[2], expected_result,
            "ASRS #0 result for Rm={:#010X}",
            rm_value
        );
        assert_eq!(
            state.reg.apsr.c, sign_bit_set,
            "ASRS #0 C must equal sign bit for Rm={:#010X}",
            rm_value
        );
    }
}

/// Deterministic symmetry counterpart to `lsrs_asrs_imm5_shift_by_32_deterministic`:
/// LSLS with `imm5 == 0` is the "MOVS Rd, Rm" alias — result = Rm,
/// N/Z from Rm, C preserved. The `lsls_imm5_preserves_c_with_c_set`
/// sweep relies on proptest randomly drawing imm5=0 (~2 hits per 64
/// cases per polarity). This test drives imm5=0 directly with a
/// non-trivial Rm to make the "no shift, C preserved, NZ from Rm"
/// path impossible to miss.
#[test]
fn lsls_imm5_zero_preserves_c_deterministic() {
    // Four cases form a 2×2 Cartesian product over (C_init × N) with Z
    // swept by choosing Rm ∈ {0, nonzero}. Together they exercise every
    // combination of (C polarity, N polarity, Z polarity) that matters
    // for the "preserve C, update N/Z from Rm" claim.
    for (c_init, rm_value, expected_n, expected_z) in [
        (true, 0x8000_0000_u32, true, false),  // C=1 preserved, N=1, Z=0
        (false, 0x0000_0000_u32, false, true), // C=0 preserved, N=0, Z=1
        (true, 0x0000_0000_u32, false, true),  // C=1 preserved, N=0, Z=1
        (false, 0x8000_0000_u32, true, false), // C=0 preserved, N=1, Z=0
    ] {
        let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
        // LSLS Rd=r2, Rm=r1, imm5=0 → 0x0000 | (0 << 6) | (1 << 3) | 2 = 0x000A
        let word: u16 = (1 << 3) | 2;
        bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
        let mut state = init_rp2040_state();
        state.reg.r[1] = rm_value;
        state.reg.apsr.c = c_init;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(
            state.reg.r[2], rm_value,
            "LSLS #0 result must equal Rm for Rm={:#010X}",
            rm_value
        );
        assert_eq!(
            state.reg.apsr.c, c_init,
            "LSLS #0 must preserve C for Rm={:#010X}, C_init={}",
            rm_value, c_init
        );
        assert_eq!(
            state.reg.apsr.n, expected_n,
            "LSLS #0 N flag for Rm={:#010X}",
            rm_value
        );
        assert_eq!(
            state.reg.apsr.z, expected_z,
            "LSLS #0 Z flag for Rm={:#010X}",
            rm_value
        );
    }
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 11 — Thumb-16 MOV/CMP/ADD/SUB (imm8)
// ---------------------------------------------------------------------------
//
// MOVS/CMP/ADDS/SUBS Rdn, #imm8 close out the Thumb-16 group at
// `top5 = 00100..00111` (decode.rs lines 425-436). Shape notes vs
// Step 10:
//
// * MOVS imm8 has only **2 operands** (`Rd`, `imm8`) — Rd is
//   destination-only and needs no init. This is the first spec in
//   Phase S with no environment operand at all. Also semantically
//   unique: N is **always false** (imm8 ≤ 0xFF, bit31 can never be
//   set), and both C and V are unchanged.
// * CMP imm8 is flag-only (like CMP reg): computes `Rn - imm8`,
//   updates NZCV, does **not** write Rn. `[Rn, imm8, init_Rn]`.
// * ADDS/SUBS imm8 use a 2-operand Rdn (both source and destination)
//   layout distinct from ADDS/SUBS imm3 — which use a 3-operand
//   (Rd, Rn, imm3) layout. Here the destination is the same register
//   as the source: `[Rdn, imm8, init_Rdn]`.

#[test]
fn movs_imm8_spec_validates() {
    let errors = spec_validator::validate(&MOVS_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn movs_imm8_runner_256_cases() {
    run_with(&MOVS_IMM8, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("MOVS_IMM8 should pass 256 random iterations");
}

#[test]
fn cmp_imm8_spec_validates() {
    let errors = spec_validator::validate(&CMP_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn cmp_imm8_runner_256_cases() {
    run_with(&CMP_IMM8, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("CMP_IMM8 should pass 256 random iterations");
}

#[test]
fn adds_imm8_spec_validates() {
    let errors = spec_validator::validate(&ADDS_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn adds_imm8_runner_256_cases() {
    run_with(&ADDS_IMM8, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ADDS_IMM8 should pass 256 random iterations");
}

#[test]
fn subs_imm8_spec_validates() {
    let errors = spec_validator::validate(&SUBS_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn subs_imm8_runner_256_cases() {
    run_with(&SUBS_IMM8, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("SUBS_IMM8 should pass 256 random iterations");
}

/// Polarity sweep for MOVS imm8: C and V are unchanged regardless of
/// the immediate or the destination register. Default `CpuState::default()`
/// starts with C=V=false, so the "unchanged" properties would pass
/// trivially if both pre and post default to false. Force all 4 (C, V)
/// polarity combinations × 64 cases and confirm both flags survive.
#[test]
fn movs_imm8_preserves_c_and_v_from_arbitrary_initial_flags() {
    for (c_init, v_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = init_rp2040_state();
            s.reg.apsr.c = c_init;
            s.reg.apsr.v = v_init;
            s
        };
        run_with(&MOVS_IMM8, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "MOVS_IMM8 failed with init (C={}, V={}): {} ({})",
                c_init, v_init, e.property_name, e.detail
            )
        });
    }
}

/// Deterministic MOVS imm8 N-always-false guarantee. `imm8 ≤ 0xFF` so
/// bit31 is *structurally* 0 — N must always be false after MOVS
/// imm8, regardless of the pre-state. Seed N=true in pre-state and
/// run 64 cases per polarity to prove MOVS imm8 clears N.
#[test]
fn movs_imm8_always_clears_n() {
    for n_init in [false, true] {
        let init = move || {
            let mut s = init_rp2040_state();
            s.reg.apsr.n = n_init;
            s
        };
        run_with(&MOVS_IMM8, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "MOVS_IMM8 failed with N_init={}: {} ({})",
                n_init, e.property_name, e.detail
            )
        });
    }
}

/// Deterministic check that CMP imm8 does not mutate Rn. 256 proptest
/// cases already verify the `Rn unchanged` property, but Rn aliasing
/// with imm8 encoding bits makes this worth a hand-seeded sanity
/// check: set Rn=r0..r7 to a sentinel and verify all survive CMP.
#[test]
fn cmp_imm8_never_writes_rn_deterministic() {
    // Hand-encode CMP r3, #42 → 0x2800 | (3 << 8) | 42 = 0x2B2A
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    let word: u16 = 0x2800 | (3 << 8) | 42;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    // Sentinel in all low regs; r3 is the compared value.
    for (i, r) in state.reg.r[..8].iter_mut().enumerate() {
        *r = 0xA5A5_0000 | (i as u32);
    }
    state.reg.r[3] = 100; // so 100 - 42 > 0 (no borrow, positive result)
    let before = state.reg.r;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r, before, "CMP imm8 must not write any register");
    // Flags reflect 100 - 42 = 58: positive, nonzero, no borrow, no overflow.
    assert!(!state.reg.apsr.n, "N must be false for 100 - 42 = 58");
    assert!(!state.reg.apsr.z, "Z must be false for nonzero result");
    assert!(
        state.reg.apsr.c,
        "C must be true (no borrow in ARM convention)"
    );
    assert!(!state.reg.apsr.v, "V must be false (no signed overflow)");
}

// ---------------------------------------------------------------------------
