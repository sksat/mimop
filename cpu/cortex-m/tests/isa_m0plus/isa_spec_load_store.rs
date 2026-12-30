//! Phase S-2 Steps 12, 13, 15, 16, 17, 21 — Thumb-16 Load/Store
//! immediate, register, literal, and SP/PC-relative forms.

mod common;
use common::*;

// Phase S-2 Step 12 — Thumb-16 LDR Rt, [Rn, #imm5] (T1)
// ---------------------------------------------------------------------------
//
// First memory-touching Layer 1 spec. The runner's setup callback
// already receives `&mut MockBus`, so LDR can be expressed without
// any framework changes: setup pre-writes the expected "loaded
// value" at the effective address, and the property asserts that Rt
// gained exactly that value after execute.
//
// The operand layout adds a new environment operand `init_mem_value`
// (u32) which setup hands to `bus.write32`. `Rn` is seeded to a
// fixed safe base (`RUNNER_RAM_BASE + 0x1000`) that is well away
// from the instruction word at `RUNNER_RAM_BASE` and leaves room
// for the largest imm5*4 offset (124 bytes) inside the 16 KiB
// runner RAM window.
//
// STR imm5 and the other load/store variants (LDRB/STRB, LDRH/STRH,
// reg-form, literal, SP-relative) will follow in later steps. STR
// needs a runner extension for **post-bus observation** (the
// property must verify a write happened); LDR does not, because
// the loaded value is determined entirely by the `init_mem_value`
// env operand that setup already knows.

#[test]
fn ldr_imm5_spec_validates() {
    let errors = spec_validator::validate(&LDR_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldr_imm5_runner_256_cases() {
    run_with(&LDR_IMM5, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDR_IMM5 should pass 256 random iterations");
}

/// Deterministic round-trip for LDR imm5: hand-encode `LDR r2, [r1, #8]`
/// (word offset 2), place a sentinel at `RAM_BASE + 0x1008`, and
/// verify that after execute `r2` carries the sentinel and `r1` is
/// unchanged (the Rt != Rn path). Complements the 256-case runner
/// test by pinning a specific known value so a regression in the
/// memory path can be diagnosed directly without shrink output.
#[test]
fn ldr_imm5_deterministic_roundtrip() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // LDR r2, [r1, #8] → imm5 = 2 (word index), Rn=r1, Rt=r2.
    // Encoding: `01101 imm5[5] Rn[3] Rt[3]` = 0x6800 | (2 << 6) | (1 << 3) | 2
    let word: u16 = 0x6800 | (2 << 6) | (1 << 3) | 2;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    let effective_addr = rn_base + 8; // imm5=2 → word offset 2 → byte offset 8
    let sentinel: u32 = 0xDEAD_BEEF;
    bus.write32(&(), effective_addr, sentinel).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base;
    // Seed r2 to a distinct value so a "no-op" bug would fail loudly.
    state.reg.r[2] = 0x1234_5678;
    // Seed all flags to verify LDR does not touch them.
    state.reg.apsr.n = true;
    state.reg.apsr.z = true;
    state.reg.apsr.c = true;
    state.reg.apsr.v = true;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[2], sentinel, "LDR must load sentinel into Rt");
    assert_eq!(state.reg.r[1], rn_base, "LDR must not modify Rn");
    assert!(state.reg.apsr.n, "LDR must not clear N");
    assert!(state.reg.apsr.z, "LDR must not clear Z");
    assert!(state.reg.apsr.c, "LDR must not clear C");
    assert!(state.reg.apsr.v, "LDR must not clear V");
    assert_eq!(
        state.reg.pc,
        RUNNER_RAM_BASE + 2,
        "LDR PC must advance by 2"
    );
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 13 — LDR literal (PC-relative) + LDR [SP, #imm8]
// ---------------------------------------------------------------------------
//
// Two more load variants that use the memory-seeding setup pattern
// established in Step 12:
//
// * **LDR literal** (`LDR Rt, [PC, #imm8]`, T1) — effective address
//   is `Align(PC+4, 4) + imm8*4`. The Thumb pipelining offset
//   (`PC+4`) is abstracted by the SUT's `literal_base_pc()` helper;
//   the spec's setup mirrors that formula exactly. imm8 ∈ [0, 255]
//   gives a max offset of 1020 bytes from the aligned base, safely
//   inside the 16 KiB runner RAM window.
//
// * **LDR SP-relative** (`LDR Rt, [SP, #imm8]`, T2) — effective
//   address is `SP + imm8*4`. Because `init_rp2040_state()` sets
//   `sp_main` to the *top* of the RAM window (RAM_BASE + 0x4000),
//   setup must **override SP** to `pc + 0x2000` so that
//   `SP + imm8*4` lands safely inside the window. The SP override
//   is captured in the pre_state snapshot (which the runner takes
//   after setup), so the `SP unchanged` property can verify that
//   execute did not clobber the overridden value.

#[test]
fn ldr_literal_spec_validates() {
    let errors = spec_validator::validate(&LDR_LITERAL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldr_literal_runner_256_cases() {
    run_with(&LDR_LITERAL, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDR_LITERAL should pass 256 random iterations");
}

#[test]
fn ldr_sp_imm8_spec_validates() {
    let errors = spec_validator::validate(&LDR_SP_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldr_sp_imm8_runner_256_cases() {
    run_with(&LDR_SP_IMM8, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDR_SP_IMM8 should pass 256 random iterations");
}

/// Deterministic LDR literal round-trip: hand-encode
/// `LDR r3, [PC, #16]` (imm8=4, byte offset 16), place sentinel at
/// `Align(PC+4, 4) + 16`, verify r3 gets the sentinel and flags
/// are untouched.
#[test]
fn ldr_literal_deterministic_roundtrip() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // LDR r3, [PC, #16] → encoding 0x4800 | (3 << 8) | 4 = 0x4B04
    let word: u16 = 0x4800 | (3 << 8) | 4;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    // base_pc = Align(PC+4, 4) = (0x20000000 + 4) & !3 = 0x20000004
    let base_pc = (RUNNER_RAM_BASE + 4) & !3;
    let effective_addr = base_pc + 4 * 4; // imm8=4 → byte offset 16
    let sentinel: u32 = 0xCAFE_BABE;
    bus.write32(&(), effective_addr, sentinel).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[3] = 0x1111_1111; // distinct from sentinel
    state.reg.apsr.n = true;
    state.reg.apsr.z = true;
    state.reg.apsr.c = true;
    state.reg.apsr.v = true;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(
        state.reg.r[3], sentinel,
        "LDR literal must load sentinel into Rt"
    );
    assert!(state.reg.apsr.n, "LDR literal must not clear N");
    assert!(state.reg.apsr.z, "LDR literal must not clear Z");
    assert!(state.reg.apsr.c, "LDR literal must not clear C");
    assert!(state.reg.apsr.v, "LDR literal must not clear V");
    assert_eq!(state.reg.pc, RUNNER_RAM_BASE + 2, "PC must advance by 2");
}

/// Deterministic LDR SP-relative round-trip: hand-encode
/// `LDR r5, [SP, #20]` (imm8=5, byte offset 20), override SP to a
/// safe base, place sentinel at SP+20, verify r5 gets the sentinel,
/// SP and flags are untouched.
#[test]
fn ldr_sp_imm8_deterministic_roundtrip() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // LDR r5, [SP, #20] → 0x9800 | (5 << 8) | 5 = 0x9D05
    let word: u16 = 0x9800 | (5 << 8) | 5;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let sp_base = RUNNER_RAM_BASE + 0x2000;
    let effective_addr = sp_base + 5 * 4; // imm8=5 → byte offset 20
    let sentinel: u32 = 0xFACE_FEED;
    bus.write32(&(), effective_addr, sentinel).unwrap();
    let mut state = init_rp2040_state();
    state.reg.sp_main = sp_base; // override SP to safe region
    state.reg.r[5] = 0x2222_2222;
    state.reg.apsr.n = true;
    state.reg.apsr.z = true;
    state.reg.apsr.c = true;
    state.reg.apsr.v = true;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(
        state.reg.r[5], sentinel,
        "LDR [SP] must load sentinel into Rt"
    );
    assert_eq!(state.reg.sp(), sp_base, "LDR [SP] must not modify SP");
    assert!(state.reg.apsr.n, "LDR [SP] must not clear N");
    assert!(state.reg.apsr.z, "LDR [SP] must not clear Z");
    assert!(state.reg.apsr.c, "LDR [SP] must not clear C");
    assert!(state.reg.apsr.v, "LDR [SP] must not clear V");
    assert_eq!(state.reg.pc, RUNNER_RAM_BASE + 2, "PC must advance by 2");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 15 — STR Rt, [Rn, #imm5] (T1, first store spec)
// ---------------------------------------------------------------------------
//
// First spec using `run_with_bus` for bus-observing properties. The
// store verification (`memory[Rn + imm5*4] == Rt`) is in
// `STR_IMM5_BUS_PROPERTIES`, passed alongside the spec.

#[test]
fn str_imm5_spec_validates() {
    let errors = spec_validator::validate(&STR_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn str_imm5_runner_256_cases() {
    run_with_bus(
        &STR_IMM5,
        STR_IMM5_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2040_state,
    )
    .expect("STR_IMM5 should pass 256 random iterations");
}

/// Deterministic STR round-trip: hand-encode `STR r3, [r1, #12]`
/// (imm5=3, byte offset 12), seed r3 with a sentinel, verify
/// memory at `Rn + 12` receives the sentinel and all state (Rt, Rn,
/// flags, PC) is unchanged except PC += 2.
#[test]
fn str_imm5_deterministic_roundtrip() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // STR r3, [r1, #12] → 0x6000 | (3 << 6) | (1 << 3) | 3 = 0x60CB
    let word: u16 = 0x6000 | (3 << 6) | (1 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    let effective_addr = rn_base + 3 * 4; // imm5=3 → byte offset 12
    let sentinel: u32 = 0xBAAD_FACE;
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base; // Rn
    state.reg.r[3] = sentinel; // Rt — value to store
    state.reg.apsr.n = true;
    state.reg.apsr.z = true;
    state.reg.apsr.c = true;
    state.reg.apsr.v = true;
    execute_one(&mut state, &mut bus, &()).unwrap();
    // Verify memory was written
    assert_eq!(
        bus.peek_u32(effective_addr),
        sentinel,
        "STR must write Rt to memory[Rn + imm5*4]"
    );
    // Verify registers unchanged
    assert_eq!(state.reg.r[3], sentinel, "STR must not modify Rt");
    assert_eq!(state.reg.r[1], rn_base, "STR must not modify Rn");
    // Verify flags preserved
    assert!(state.reg.apsr.n, "STR must not clear N");
    assert!(state.reg.apsr.z, "STR must not clear Z");
    assert!(state.reg.apsr.c, "STR must not clear C");
    assert!(state.reg.apsr.v, "STR must not clear V");
    assert_eq!(state.reg.pc, RUNNER_RAM_BASE + 2, "PC must advance by 2");
}

/// Aliasing coverage: when Rt == Rn, the value stored to memory
/// should be the base address (rn_base), not `init_Rt`. Verify
/// with a deterministic hand-encoded `STR r1, [r1, #0]`.
#[test]
fn str_imm5_aliased_rt_eq_rn() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // STR r1, [r1, #0] → 0x6000 | (0 << 6) | (1 << 3) | 1 = 0x6009
    let word: u16 = 0x6000 | (1 << 3) | 1;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base; // Rt == Rn == r1
    execute_one(&mut state, &mut bus, &()).unwrap();
    // STR reads r[1] = rn_base and writes it to memory[rn_base + 0]
    assert_eq!(
        bus.peek_u32(rn_base),
        rn_base,
        "STR with Rt==Rn must store the base address"
    );
    assert_eq!(
        state.reg.r[1], rn_base,
        "STR with Rt==Rn must not modify the shared register"
    );
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 16 — LDRB/STRB/LDRH/STRH Rt, [Rn, #imm5]
// ---------------------------------------------------------------------------

#[test]
fn ldrb_imm5_spec_validates() {
    let errors = spec_validator::validate(&LDRB_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldrb_imm5_runner_256_cases() {
    run_with(&LDRB_IMM5, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDRB_IMM5 should pass 256 random iterations");
}

#[test]
fn strb_imm5_spec_validates() {
    let errors = spec_validator::validate(&STRB_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn strb_imm5_runner_256_cases() {
    run_with_bus(
        &STRB_IMM5,
        STRB_IMM5_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2040_state,
    )
    .expect("STRB_IMM5 should pass 256 random iterations");
}

#[test]
fn ldrh_imm5_spec_validates() {
    let errors = spec_validator::validate(&LDRH_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldrh_imm5_runner_256_cases() {
    run_with(&LDRH_IMM5, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDRH_IMM5 should pass 256 random iterations");
}

#[test]
fn strh_imm5_spec_validates() {
    let errors = spec_validator::validate(&STRH_IMM5);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn strh_imm5_runner_256_cases() {
    run_with_bus(
        &STRH_IMM5,
        STRH_IMM5_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2040_state,
    )
    .expect("STRH_IMM5 should pass 256 random iterations");
}

/// Deterministic STRB truncation test: seed Rt with a full 32-bit
/// value and verify only the low byte is stored.
#[test]
fn strb_imm5_truncation_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // STRB r2, [r1, #5] → 0x7000 | (5 << 6) | (1 << 3) | 2 = 0x714A
    let word: u16 = 0x7000 | (5 << 6) | (1 << 3) | 2;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    let addr = rn_base + 5; // byte offset, no scaling
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base;
    state.reg.r[2] = 0xDEAD_BE42; // only 0x42 should be stored
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(bus.peek_u8(addr), 0x42, "STRB must store only the low byte");
    assert_eq!(state.reg.r[2], 0xDEAD_BE42, "STRB must not modify Rt");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 17 — Thumb-16 Load/Store register form
// ---------------------------------------------------------------------------

#[test]
fn ldr_reg_spec_validates() {
    let errors = spec_validator::validate(&LDR_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldr_reg_runner_256_cases() {
    run_with(&LDR_REG, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDR_REG should pass 256 random iterations");
}

/// Deterministic LDR_REG: hand-encode `LDR r3, [r1, r2]`, place a
/// sentinel at the effective address, verify Rt receives it.
#[test]
fn ldr_reg_deterministic_roundtrip() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // LDR r3, [r1, r2] → 0x5800 | (2<<6) | (1<<3) | 3 = 0x589B
    let word: u16 = 0x5800 | (2 << 6) | (1 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    let rm_value: u32 = 12;
    let effective_addr = rn_base + rm_value;
    let sentinel: u32 = 0xCAFE_BABE;
    bus.write32(&(), effective_addr, sentinel).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base;
    state.reg.r[2] = rm_value;
    state.reg.r[3] = 0x1234_5678;
    state.reg.apsr.n = true;
    state.reg.apsr.c = true;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[3], sentinel, "LDR reg result");
    assert_eq!(state.reg.r[1], rn_base, "Rn unchanged");
    assert_eq!(state.reg.r[2], rm_value, "Rm unchanged");
    assert!(state.reg.apsr.n);
    assert!(state.reg.apsr.c);
    assert_eq!(state.reg.pc, RUNNER_RAM_BASE + 2);
}

/// Aliasing coverage for LDR_REG: when Rn == Rm, the effective
/// address is `2 * r[Rn]`. Pre-seed `r[1] = (RAM_BASE + 0x800) / 2`
/// so the load reads from `RAM_BASE + 0x800`.
#[test]
fn ldr_reg_aliased_rn_eq_rm() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // LDR r3, [r1, r1] → 0x5800 | (1<<6) | (1<<3) | 3 = 0x586B
    let word: u16 = 0x5800 | (1 << 6) | (1 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let shared_value = (RUNNER_RAM_BASE + 0x800) / 2;
    let effective_addr = shared_value * 2;
    let sentinel: u32 = 0xFEED_F00D;
    bus.write32(&(), effective_addr, sentinel).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[1] = shared_value;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[3], sentinel, "LDR reg aliased Rn==Rm result");
    assert_eq!(state.reg.r[1], shared_value, "shared reg unchanged");
}

#[test]
fn str_reg_spec_validates() {
    let errors = spec_validator::validate(&STR_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn str_reg_runner_256_cases() {
    run_with_bus(
        &STR_REG,
        STR_REG_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2040_state,
    )
    .expect("STR_REG should pass 256 random iterations");
}

/// Deterministic STR_REG: seed Rt, verify memory[Rn + Rm] receives it.
#[test]
fn str_reg_deterministic_roundtrip() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // STR r3, [r1, r2] → 0x5000 | (2<<6) | (1<<3) | 3 = 0x509B
    let word: u16 = 0x5000 | (2 << 6) | (1 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    let rm_value: u32 = 16;
    let addr = rn_base + rm_value;
    let sentinel: u32 = 0xBADC_AB1E;
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base;
    state.reg.r[2] = rm_value;
    state.reg.r[3] = sentinel;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(bus.peek_u32(addr), sentinel, "STR reg memory write");
    assert_eq!(state.reg.r[3], sentinel, "Rt unchanged");
    assert_eq!(state.reg.r[1], rn_base, "Rn unchanged");
    assert_eq!(state.reg.r[2], rm_value, "Rm unchanged");
    assert_eq!(state.reg.pc, RUNNER_RAM_BASE + 2);
}

#[test]
fn ldrh_reg_spec_validates() {
    let errors = spec_validator::validate(&LDRH_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldrh_reg_runner_256_cases() {
    run_with(&LDRH_REG, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDRH_REG should pass 256 random iterations");
}

#[test]
fn strh_reg_spec_validates() {
    let errors = spec_validator::validate(&STRH_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn strh_reg_runner_256_cases() {
    run_with_bus(
        &STRH_REG,
        STRH_REG_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2040_state,
    )
    .expect("STRH_REG should pass 256 random iterations");
}

#[test]
fn ldrb_reg_spec_validates() {
    let errors = spec_validator::validate(&LDRB_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldrb_reg_runner_256_cases() {
    run_with(&LDRB_REG, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDRB_REG should pass 256 random iterations");
}

#[test]
fn strb_reg_spec_validates() {
    let errors = spec_validator::validate(&STRB_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn strb_reg_runner_256_cases() {
    run_with_bus(
        &STRB_REG,
        STRB_REG_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2040_state,
    )
    .expect("STRB_REG should pass 256 random iterations");
}

#[test]
fn ldrsb_reg_spec_validates() {
    let errors = spec_validator::validate(&LDRSB_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldrsb_reg_runner_256_cases() {
    run_with(&LDRSB_REG, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDRSB_REG should pass 256 random iterations");
}

/// Deterministic LDRSB sign-extension: seed memory with 0x80 (-128 as
/// i8) and verify Rt receives 0xFFFF_FF80 (sign-extended to 32-bit).
#[test]
fn ldrsb_reg_sign_extend_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // LDRSB r3, [r1, r2] → 0x5600 | (2<<6) | (1<<3) | 3 = 0x569B
    let word: u16 = 0x5600 | (2 << 6) | (1 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    bus.write8(&(), rn_base + 5, 0x80).unwrap(); // -128 as i8
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base;
    state.reg.r[2] = 5;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(
        state.reg.r[3], 0xFFFF_FF80,
        "LDRSB must sign-extend 0x80 to 0xFFFF_FF80"
    );
}

#[test]
fn ldrsh_reg_spec_validates() {
    let errors = spec_validator::validate(&LDRSH_REG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn ldrsh_reg_runner_256_cases() {
    run_with(&LDRSH_REG, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("LDRSH_REG should pass 256 random iterations");
}

/// Deterministic LDRSH sign-extension: seed memory with 0x8000 (most
/// negative i16) and verify Rt receives 0xFFFF_8000.
#[test]
fn ldrsh_reg_sign_extend_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // LDRSH r3, [r1, r2] → 0x5E00 | (2<<6) | (1<<3) | 3 = 0x5E9B
    let word: u16 = 0x5E00 | (2 << 6) | (1 << 3) | 3;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    bus.write16(&(), rn_base + 4, 0x8000).unwrap();
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base;
    state.reg.r[2] = 4;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(
        state.reg.r[3], 0xFFFF_8000,
        "LDRSH must sign-extend 0x8000 to 0xFFFF_8000"
    );
}

/// Deterministic STRH truncation test: seed Rt with a full 32-bit
/// value and verify only the low halfword is stored.
#[test]
fn strh_imm5_truncation_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // STRH r2, [r1, #6] → imm5=3 (halfword offset). 0x8000 | (3 << 6) | (1 << 3) | 2 = 0x80CA
    let word: u16 = 0x8000 | (3 << 6) | (1 << 3) | 2;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let rn_base = RUNNER_RAM_BASE + 0x1000;
    let addr = rn_base + 3 * 2; // halfword scaling: imm5=3 → 6 bytes
    let mut state = init_rp2040_state();
    state.reg.r[1] = rn_base;
    state.reg.r[2] = 0xDEAD_BEEF; // only 0xBEEF should be stored
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(
        bus.peek_u16(addr),
        0xBEEF,
        "STRH must store only the low halfword"
    );
    assert_eq!(state.reg.r[2], 0xDEAD_BEEF, "STRH must not modify Rt");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 21 — Thumb-16 SP-relative / PC-relative ADR family
// ---------------------------------------------------------------------------

#[test]
fn adr_spec_validates() {
    let errors = spec_validator::validate(&ADR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn adr_runner_256_cases() {
    run_with(&ADR, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ADR should pass 256 random iterations");
}

#[test]
fn add_sp_imm8_spec_validates() {
    let errors = spec_validator::validate(&ADD_SP_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn add_sp_imm8_runner_256_cases() {
    run_with(&ADD_SP_IMM8, RunConfig { cases: 256 }, init_rp2040_state)
        .expect("ADD_SP_IMM8 should pass 256 random iterations");
}

#[test]
fn adjust_sp_add_spec_validates() {
    let errors = spec_validator::validate(&ADJUST_SP_ADD);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn adjust_sp_add_runner_128_cases() {
    // 128 cases = imm7 domain size; proptest will sample heavily here.
    run_with(&ADJUST_SP_ADD, RunConfig { cases: 128 }, init_rp2040_state)
        .expect("ADJUST_SP_ADD should pass 128 random iterations");
}

#[test]
fn adjust_sp_sub_spec_validates() {
    let errors = spec_validator::validate(&ADJUST_SP_SUB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn adjust_sp_sub_runner_128_cases() {
    run_with(&ADJUST_SP_SUB, RunConfig { cases: 128 }, init_rp2040_state)
        .expect("ADJUST_SP_SUB should pass 128 random iterations");
}

#[test]
fn str_sp_imm8_spec_validates() {
    let errors = spec_validator::validate(&STR_SP_IMM8);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn str_sp_imm8_runner_256_cases() {
    run_with_bus(
        &STR_SP_IMM8,
        STR_SP_IMM8_BUS_PROPERTIES,
        RunConfig { cases: 256 },
        init_rp2040_state,
    )
    .expect("STR_SP_IMM8 should pass 256 random iterations");
}

/// Deterministic ADR: `ADR r3, #16` should give Rd = (PC + 4 & !3) + 16.
#[test]
fn adr_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // ADR r3, #16 → 0xA000 | (3 << 8) | (16/4) = 0xA304
    let word: u16 = 0xA000 | (3 << 8) | 4;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    let pc = state.reg.pc;
    execute_one(&mut state, &mut bus, &()).unwrap();
    let expected = ((pc + 4) & !3) + 16;
    assert_eq!(state.reg.r[3], expected);
    assert_eq!(state.reg.pc, pc + 2);
}

/// Deterministic ADD SP, #imm7: SP grows by imm7*4.
#[test]
fn adjust_sp_add_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // ADD SP, #20 → 0xB000 | (20/4) = 0xB005
    let word: u16 = 0xB000 | 5;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    let initial_sp = RUNNER_RAM_BASE + 0x2000;
    state.reg.sp_main = initial_sp;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.sp_main, initial_sp + 20);
}

/// Deterministic SUB SP, #imm7: SP shrinks by imm7*4.
#[test]
fn adjust_sp_sub_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // SUB SP, #32 → 0xB080 | (32/4) = 0xB088
    let word: u16 = 0xB080 | 8;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let mut state = init_rp2040_state();
    let initial_sp = RUNNER_RAM_BASE + 0x2000;
    state.reg.sp_main = initial_sp;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.sp_main, initial_sp - 32);
}

/// Deterministic STR Rt, [SP, #imm8]: write a sentinel and verify
/// memory at SP + imm8*4.
#[test]
fn str_sp_imm8_deterministic() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, 0x4000);
    // STR r3, [SP, #20] → 0x9000 | (3 << 8) | (20/4) = 0x9305
    let word: u16 = 0x9000 | (3 << 8) | 5;
    bus.write16(&(), RUNNER_RAM_BASE, word).unwrap();
    let initial_sp = RUNNER_RAM_BASE + 0x2000;
    let sentinel: u32 = 0xFEED_FACE;
    let mut state = init_rp2040_state();
    state.reg.sp_main = initial_sp;
    state.reg.r[3] = sentinel;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(bus.peek_u32(initial_sp + 20), sentinel);
    assert_eq!(state.reg.sp_main, initial_sp, "SP unchanged");
    assert_eq!(state.reg.r[3], sentinel, "Rt unchanged");
}

// ---------------------------------------------------------------------------
