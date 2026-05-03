//! Phase S-2 PoC: drive the ATmega328P AVR `ADD Rd, Rr`
//! [`InstructionSpec`] through the proptest runner.
//!
//! Completes the 3-ISA proof for the Layer 1 runner (paired with
//! `soc/rp2040/tests/isa_spec_runner.rs` and
//! `soc/rp2350/tests/isa_spec_runner.rs`). AVR is the stress test:
//!
//! 1. Its execute ABI differs from Cortex-M (caller-side fetch + decode +
//!    PC advance; the [`AvrTestState`] wrapper absorbs this in the
//!    `ExecuteFn<S>` adapter).
//! 2. Its encoding has a discontiguous split field for `r` (bit 9 +
//!    bits [3:0]). The runner's MSB-first word assembly handles it
//!    uniformly, verified by the `assemble_word_handles_split_field_msb_first`
//!    unit test in `essiun-testkit`.
//! 3. Its flag set includes the half-carry (H) and sign (S = N XOR V)
//!    flags, so the property count for a single instruction is 8
//!    (vs RP2040 ADDS's 6).
//!
//! The fact that a single [`InstructionSpec<S>`] IR expresses all three
//! ISAs without any runner-side branch is the Phase S-0 paper-design
//! claim that S-2 turns into a running test.
//!
//! # Note on the state.flash pre-assembled word
//!
//! The current [`AVR_ADD`] spec's setup adapter hand-assembles the
//! instruction word into `state.flash[0..2]` (see
//! `soc/atmega328p/src/isa_spec.rs::setup_avr_add`). The runner also
//! assembles its own word and writes it to `MockBus` at `RUNNER_RAM_BASE`,
//! but the AVR execute adapter reads from `state.flash` (Harvard
//! memory) so the MockBus copy is ignored. The drift test below
//! verifies that the two *formulae* stay in sync: if a future change
//! to `AVR_ADD_ENCODING`'s bit ranges silently misaligned the runner's
//! assembler and `setup_avr_add`'s hand formula, the 1024-combination
//! sweep would fail loudly. This does **not** cover the separate
//! failure mode "setup drops its hand-assembly entirely and expects the
//! runner's MockBus copy to be read" — that scenario would make every
//! iteration decode `0x0000` and is caught by the 256-case runner test.

use essiun_atmega328p::isa_spec::{
    AVR_ADC, AVR_ADD, AVR_ADIW, AVR_AND, AVR_ANDI, AVR_ASR, AVR_BCLR, AVR_BLD, AVR_BRBC, AVR_BRBS,
    AVR_BREAK, AVR_BSET, AVR_BST, AVR_CALL, AVR_CBI, AVR_COM, AVR_CP, AVR_CPC, AVR_CPI, AVR_CPSE,
    AVR_DEC, AVR_EOR, AVR_FMUL, AVR_FMULS, AVR_FMULSU, AVR_ICALL, AVR_IJMP, AVR_IN, AVR_INC,
    AVR_JMP, AVR_LD_X, AVR_LD_X_DEC, AVR_LD_X_INC, AVR_LD_Y_DEC, AVR_LD_Y_INC, AVR_LD_Z_DEC,
    AVR_LD_Z_INC, AVR_LDD_Y, AVR_LDD_Z, AVR_LDI, AVR_LDS, AVR_LPM, AVR_LPMZ, AVR_LPMZINC, AVR_LSR,
    AVR_MOV, AVR_MOVW, AVR_MUL, AVR_MULS, AVR_MULSU, AVR_NEG, AVR_NOP, AVR_OR, AVR_ORI, AVR_OUT,
    AVR_POP, AVR_PUSH, AVR_RCALL, AVR_RET, AVR_RETI, AVR_RJMP, AVR_ROR, AVR_SBC, AVR_SBCI, AVR_SBI,
    AVR_SBIC, AVR_SBIS, AVR_SBIW, AVR_SBRC, AVR_SBRS, AVR_SLEEP, AVR_ST_X, AVR_ST_X_DEC,
    AVR_ST_X_INC, AVR_ST_Y_DEC, AVR_ST_Y_INC, AVR_ST_Z_DEC, AVR_ST_Z_INC, AVR_STD_Y, AVR_STD_Z,
    AVR_STS, AVR_SUB, AVR_SUBI, AVR_SWAP, AVR_WDR, AvrTestState,
};
use essiun_core::bus::{BusAccessor, MockBus};
use essiun_core::isa_spec::{BitRange, OperandField, spec_validator};
use essiun_testkit::properties::{RUNNER_RAM_BASE, RUNNER_RAM_SIZE, RunConfig, run_with};

#[test]
fn avr_add_spec_validates() {
    let errors = spec_validator::validate(&AVR_ADD);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_add_runner_256_cases() {
    run_with(&AVR_ADD, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ADD should pass 256 random iterations");
}

/// Drift guard for the duplicated word-assembly in `setup_avr_add`.
///
/// This mirrors the hand-encoding done inside `setup_avr_add`:
///   `0x0C00 | (r[4] << 9) | (d[4:0] << 4) | r[3:0]`
/// and compares it to the runner's `assemble_instruction_word` output
/// by manually running the runner's MSB-first algorithm. If the two
/// diverge (e.g., someone adjusts the `AVR_ADD_ENCODING` bit ranges
/// without updating `setup_avr_add`), this test fails *loudly* with a
/// specific mismatch diagnosis rather than surfacing as a mysterious
/// property failure in `avr_add_runner_256_cases`.
#[test]
fn avr_add_hand_encoded_word_matches_runner_assembly() {
    // Sweep every (d, r) pair — 32 × 32 = 1024 combinations — to catch
    // split-field misalignment on any bit.
    for d in 0..32u32 {
        for r in 0..32u32 {
            let hand = hand_encode_avr_add(d, r);
            let via_runner = runner_style_assemble(d, r);
            assert_eq!(
                hand, via_runner,
                "drift detected at d={}, r={}: setup_avr_add produced {:#06X} but \
                 runner's assemble_instruction_word would produce {:#06X}",
                d, r, hand, via_runner
            );
        }
    }
}

/// Exact copy of the formula in `setup_avr_add` (see
/// `soc/atmega328p/src/isa_spec.rs`).
fn hand_encode_avr_add(d: u32, r: u32) -> u16 {
    0x0C00_u16
        | (((r as u16) & 0x10) << 5)  // r[4] → bit 9
        | (((d as u16) & 0x1F) << 4)  // d[4:0] → bits [8:4]
        | ((r as u16) & 0x0F) // r[3:0] → bits [3:0]
}

/// Reproduce what `testkit::properties::assemble_instruction_word`
/// would produce for `AVR_ADD_ENCODING`. Kept inline here rather than
/// exposing the runner-internal function as `pub` so that the drift
/// guard stays independent of runner internals.
fn runner_style_assemble(d: u32, r: u32) -> u16 {
    let base: u32 = 0x0000_0C00;
    // AVR_ADD_ENCODING fields, copied for the drift guard.
    let fields: &[OperandField] = &[
        OperandField {
            name: "d",
            bits: &[BitRange { lsb: 4, width: 5 }],
        },
        OperandField {
            name: "r",
            bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
        },
    ];
    let values = [d as u64, r as u64];
    let mut word = base;
    for (i, field) in fields.iter().enumerate() {
        let value = values[i];
        let total: u32 = field.bits.iter().map(|b| b.width as u32).sum();
        let mut remaining = total;
        for range in field.bits {
            remaining -= range.width as u32;
            let mask: u64 = (1u64 << range.width) - 1;
            let chunk = (value >> remaining) & mask;
            word |= (chunk as u32) << range.lsb;
        }
    }
    word as u16
}

/// Sanity check: the hand-encoded word from `setup_avr_add` also round-
/// trips through a MockBus write + read using the runner's convention
/// (LE at `RUNNER_RAM_BASE`). This catches endianness accidents if the
/// runner's `write_instruction_word` ever changes.
#[test]
fn mockbus_roundtrip_matches_hand_encoding() {
    let mut bus = MockBus::new(RUNNER_RAM_BASE, RUNNER_RAM_SIZE);
    let word = hand_encode_avr_add(0x1F, 0x15);
    bus.write16(&(), RUNNER_RAM_BASE, word)
        .expect("MockBus write16 at base should succeed");
    let read = bus
        .read16(&(), RUNNER_RAM_BASE)
        .expect("MockBus read16 at base should succeed");
    assert_eq!(read, word);
}

// ---------------------------------------------------------------------------
// AVR SUB Rd, Rr (Phase S-2 Step 3) — borrow semantics opposite to ARM
// ---------------------------------------------------------------------------

#[test]
fn avr_sub_spec_validates() {
    let errors = spec_validator::validate(&AVR_SUB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sub_runner_256_cases() {
    run_with(&AVR_SUB, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_SUB should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// AVR AND Rd, Rr (Phase S-2 Step 3) — first AVR spec with V-cleared
// and C/H-unchanged properties
// ---------------------------------------------------------------------------

#[test]
fn avr_and_spec_validates() {
    let errors = spec_validator::validate(&AVR_AND);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_and_runner_256_cases() {
    run_with(&AVR_AND, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_AND should pass 256 random iterations");
}

/// Pre-state flag polarity sweep: AND preserves C and H regardless of
/// their initial values. Proptest's default init sets both to `false`
/// every iteration, so the "unchanged" properties need a deterministic
/// sweep over the 4 (C, H) polarity combinations to get real coverage.
#[test]
fn avr_and_preserves_c_and_h_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_C, SREG_H};
    for (c_init, h_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(SREG_C, c_init);
            s.cpu.set_flag(SREG_H, h_init);
            s
        };
        run_with(&AVR_AND, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_AND failed with init (C={}, H={}): {} ({})",
                c_init, h_init, e.property_name, e.detail
            )
        });
    }
}

// ---------------------------------------------------------------------------
// AVR EOR / OR (Phase S-2 Step 5) — logic siblings of AND
// ---------------------------------------------------------------------------

#[test]
fn avr_eor_spec_validates() {
    let errors = spec_validator::validate(&AVR_EOR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_eor_runner_256_cases() {
    run_with(&AVR_EOR, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_EOR should pass 256 random iterations");
}

#[test]
fn avr_or_spec_validates() {
    let errors = spec_validator::validate(&AVR_OR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_or_runner_256_cases() {
    run_with(&AVR_OR, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_OR should pass 256 random iterations");
}

/// Shared polarity sweep: like AVR AND, EOR and OR preserve C and H
/// regardless of initial values. Sweep all 4 (C_init, H_init) combos
/// against both specs to catch a regression where the "unchanged"
/// property silently passes when pre and post both default to false.
#[test]
fn avr_eor_or_preserve_c_and_h_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_C, SREG_H};
    for spec in [&AVR_EOR, &AVR_OR] {
        for (c_init, h_init) in [(false, false), (false, true), (true, false), (true, true)] {
            let init = move || {
                let mut s = AvrTestState::new();
                s.cpu.set_flag(SREG_C, c_init);
                s.cpu.set_flag(SREG_H, h_init);
                s
            };
            run_with(spec, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
                panic!(
                    "{} failed with init (C={}, H={}): {} ({})",
                    spec.name, c_init, h_init, e.property_name, e.detail
                )
            });
        }
    }
}

// ---------------------------------------------------------------------------
// AVR MOV / CP (Phase S-2 Step 6)
// ---------------------------------------------------------------------------

#[test]
fn avr_mov_spec_validates() {
    let errors = spec_validator::validate(&AVR_MOV);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_mov_runner_256_cases() {
    run_with(&AVR_MOV, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_MOV should pass 256 random iterations");
}

/// Whole-SREG sweep for MOV: the "SREG entirely unchanged" property
/// passes trivially when pre.sreg == post.sreg == 0 (default init).
/// Seed each of the 8 flags individually and verify MOV still passes,
/// catching a regression where MOV accidentally clears SREG on copy.
#[test]
fn avr_mov_preserves_all_sreg_flags() {
    use essiun_atmega328p::cpu::state::{
        SREG_C, SREG_H, SREG_I, SREG_N, SREG_S, SREG_T, SREG_V, SREG_Z,
    };
    for flag in [
        SREG_C, SREG_Z, SREG_N, SREG_V, SREG_S, SREG_H, SREG_T, SREG_I,
    ] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(flag, true);
            s
        };
        run_with(&AVR_MOV, RunConfig { cases: 32 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_MOV failed with only SREG bit {} set: {} ({})",
                flag, e.property_name, e.detail
            )
        });
    }
}

#[test]
fn avr_cp_spec_validates() {
    let errors = spec_validator::validate(&AVR_CP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_cp_runner_256_cases() {
    run_with(&AVR_CP, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_CP should pass 256 random iterations");
}

/// CP polarity sweep for the "T and I unchanged" property. Default
/// SREG starts with T=I=0; a bogus "unchanged" check that compares
/// post=false against pre=false would silently pass. Seed T and/or I
/// to 1 and re-run 64 cases per combo.
#[test]
fn avr_cp_preserves_t_and_i_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_I, SREG_T};
    for (t_init, i_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(SREG_T, t_init);
            s.cpu.set_flag(SREG_I, i_init);
            s
        };
        run_with(&AVR_CP, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_CP failed with init (T={}, I={}): {} ({})",
                t_init, i_init, e.property_name, e.detail
            )
        });
    }
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 28 — AVR carry-aware variants (ADC / SBC / CPC)
// ---------------------------------------------------------------------------

#[test]
fn avr_adc_spec_validates() {
    let errors = spec_validator::validate(&AVR_ADC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_adc_runner_512_cases() {
    // 4 init_CZ polarities × 256 register-pair samples → 512 cases
    // give substantial polarity coverage on both pre.C and pre.Z.
    run_with(&AVR_ADC, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_ADC should pass 512 random iterations");
}

#[test]
fn avr_sbc_spec_validates() {
    let errors = spec_validator::validate(&AVR_SBC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sbc_runner_512_cases() {
    run_with(&AVR_SBC, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_SBC should pass 512 random iterations");
}

#[test]
fn avr_cpc_spec_validates() {
    let errors = spec_validator::validate(&AVR_CPC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_cpc_runner_512_cases() {
    run_with(&AVR_CPC, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_CPC should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 29 — AVR system instructions (NOP / SLEEP / BREAK / WDR)
// ---------------------------------------------------------------------------

#[test]
fn avr_nop_spec_validates() {
    let errors = spec_validator::validate(&AVR_NOP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_nop_runner_256_cases() {
    run_with(&AVR_NOP, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_NOP should pass 256 random iterations");
}

#[test]
fn avr_sleep_spec_validates() {
    let errors = spec_validator::validate(&AVR_SLEEP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sleep_runner_256_cases() {
    run_with(&AVR_SLEEP, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_SLEEP should pass 256 random iterations");
}

#[test]
fn avr_wdr_spec_validates() {
    let errors = spec_validator::validate(&AVR_WDR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_wdr_runner_256_cases() {
    run_with(&AVR_WDR, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_WDR should pass 256 random iterations");
}

#[test]
fn avr_break_spec_validates() {
    let errors = spec_validator::validate(&AVR_BREAK);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_break_runner_256_cases() {
    run_with(&AVR_BREAK, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_BREAK should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 30 — AVR single-register family (COM/NEG/SWAP/INC/DEC/
// ASR/LSR/ROR)
// ---------------------------------------------------------------------------
//
// All eight share the `1001_010d_dddd_xxxx` encoding. The "unchanged"
// flag properties default to passing trivially when pre.SREG = 0
// (proptest's default state seeds zeros). Each spec gets:
//   1. spec_validator pass
//   2. 256-case random runner pass
//   3. an SREG-polarity sweep that re-runs with each "unchanged" flag
//      seeded to true so the unchanged checks have to detect a real bug
//      to fail.

#[test]
fn avr_com_spec_validates() {
    let errors = spec_validator::validate(&AVR_COM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_com_runner_256_cases() {
    run_with(&AVR_COM, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_COM should pass 256 random iterations");
}

#[test]
fn avr_neg_spec_validates() {
    let errors = spec_validator::validate(&AVR_NEG);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_neg_runner_256_cases() {
    run_with(&AVR_NEG, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_NEG should pass 256 random iterations");
}

#[test]
fn avr_swap_spec_validates() {
    let errors = spec_validator::validate(&AVR_SWAP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_swap_runner_256_cases() {
    run_with(&AVR_SWAP, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_SWAP should pass 256 random iterations");
}

/// SWAP must preserve every SREG bit. Default state has SREG=0 so the
/// "unchanged" properties pass trivially. Seed each flag to 1 individually
/// and re-run; an emulator regression that clears the wrong flag fails
/// here with a specific bit identified.
#[test]
fn avr_swap_preserves_all_sreg_flags() {
    use essiun_atmega328p::cpu::state::{
        SREG_C, SREG_H, SREG_I, SREG_N, SREG_S, SREG_T, SREG_V, SREG_Z,
    };
    for flag in [
        SREG_C, SREG_Z, SREG_N, SREG_V, SREG_S, SREG_H, SREG_T, SREG_I,
    ] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(flag, true);
            s
        };
        run_with(&AVR_SWAP, RunConfig { cases: 32 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_SWAP failed with only SREG bit {} set: {} ({})",
                flag, e.property_name, e.detail
            )
        });
    }
}

#[test]
fn avr_inc_spec_validates() {
    let errors = spec_validator::validate(&AVR_INC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_inc_runner_256_cases() {
    run_with(&AVR_INC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_INC should pass 256 random iterations");
}

/// INC must preserve C and H. Sweep both initial polarities so the
/// "unchanged" checks aren't masked by default-zero SREG.
#[test]
fn avr_inc_preserves_c_and_h_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_C, SREG_H};
    for (c_init, h_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(SREG_C, c_init);
            s.cpu.set_flag(SREG_H, h_init);
            s
        };
        run_with(&AVR_INC, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_INC failed with init (C={}, H={}): {} ({})",
                c_init, h_init, e.property_name, e.detail
            )
        });
    }
}

#[test]
fn avr_dec_spec_validates() {
    let errors = spec_validator::validate(&AVR_DEC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_dec_runner_256_cases() {
    run_with(&AVR_DEC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_DEC should pass 256 random iterations");
}

/// DEC must preserve C and H. Same polarity sweep as INC.
#[test]
fn avr_dec_preserves_c_and_h_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_C, SREG_H};
    for (c_init, h_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(SREG_C, c_init);
            s.cpu.set_flag(SREG_H, h_init);
            s
        };
        run_with(&AVR_DEC, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_DEC failed with init (C={}, H={}): {} ({})",
                c_init, h_init, e.property_name, e.detail
            )
        });
    }
}

#[test]
fn avr_asr_spec_validates() {
    let errors = spec_validator::validate(&AVR_ASR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_asr_runner_256_cases() {
    run_with(&AVR_ASR, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ASR should pass 256 random iterations");
}

#[test]
fn avr_lsr_spec_validates() {
    let errors = spec_validator::validate(&AVR_LSR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_lsr_runner_256_cases() {
    run_with(&AVR_LSR, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LSR should pass 256 random iterations");
}

#[test]
fn avr_ror_spec_validates() {
    let errors = spec_validator::validate(&AVR_ROR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ror_runner_512_cases() {
    // Two init_C polarities × 256 register samples → 512 cases for
    // substantial pre-state C coverage on the rotate-through-carry.
    run_with(&AVR_ROR, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_ROR should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 31 — AVR immediate-form Rd,K family (LDI/ANDI/ORI/CPI/
// SUBI/SBCI)
// ---------------------------------------------------------------------------
//
// All six restrict Rd to r16..r31 via 4-bit-encoded `d_raw` (=Rd-16).
// SBCI gets 512 cases for the 4 init_CZ polarity sweep × 128 sample
// pairs; the rest get 256.

#[test]
fn avr_ldi_spec_validates() {
    let errors = spec_validator::validate(&AVR_LDI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ldi_runner_256_cases() {
    run_with(&AVR_LDI, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LDI should pass 256 random iterations");
}

/// LDI must preserve every SREG bit. Default state has SREG=0; seed each
/// flag individually to detect a bug that flips the wrong bit.
#[test]
fn avr_ldi_preserves_all_sreg_flags() {
    use essiun_atmega328p::cpu::state::{
        SREG_C, SREG_H, SREG_I, SREG_N, SREG_S, SREG_T, SREG_V, SREG_Z,
    };
    for flag in [
        SREG_C, SREG_Z, SREG_N, SREG_V, SREG_S, SREG_H, SREG_T, SREG_I,
    ] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(flag, true);
            s
        };
        run_with(&AVR_LDI, RunConfig { cases: 32 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_LDI failed with only SREG bit {} set: {} ({})",
                flag, e.property_name, e.detail
            )
        });
    }
}

#[test]
fn avr_andi_spec_validates() {
    let errors = spec_validator::validate(&AVR_ANDI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_andi_runner_256_cases() {
    run_with(&AVR_ANDI, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ANDI should pass 256 random iterations");
}

/// ANDI/ORI preserve C and H regardless of initial state. Sweep both
/// polarities so the unchanged checks aren't masked by the default
/// zero-SREG.
#[test]
fn avr_andi_ori_preserve_c_and_h_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_C, SREG_H};
    for spec in [&AVR_ANDI, &AVR_ORI] {
        for (c_init, h_init) in [(false, false), (false, true), (true, false), (true, true)] {
            let init = move || {
                let mut s = AvrTestState::new();
                s.cpu.set_flag(SREG_C, c_init);
                s.cpu.set_flag(SREG_H, h_init);
                s
            };
            run_with(spec, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
                panic!(
                    "{} failed with init (C={}, H={}): {} ({})",
                    spec.name, c_init, h_init, e.property_name, e.detail
                )
            });
        }
    }
}

#[test]
fn avr_ori_spec_validates() {
    let errors = spec_validator::validate(&AVR_ORI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ori_runner_256_cases() {
    run_with(&AVR_ORI, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ORI should pass 256 random iterations");
}

#[test]
fn avr_cpi_spec_validates() {
    let errors = spec_validator::validate(&AVR_CPI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_cpi_runner_256_cases() {
    run_with(&AVR_CPI, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_CPI should pass 256 random iterations");
}

/// CPI preserves T and I regardless of initial state. Sweep polarities.
#[test]
fn avr_cpi_preserves_t_and_i_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_I, SREG_T};
    for (t_init, i_init) in [(false, false), (false, true), (true, false), (true, true)] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(SREG_T, t_init);
            s.cpu.set_flag(SREG_I, i_init);
            s
        };
        run_with(&AVR_CPI, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_CPI failed with init (T={}, I={}): {} ({})",
                t_init, i_init, e.property_name, e.detail
            )
        });
    }
}

#[test]
fn avr_subi_spec_validates() {
    let errors = spec_validator::validate(&AVR_SUBI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_subi_runner_256_cases() {
    run_with(&AVR_SUBI, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_SUBI should pass 256 random iterations");
}

#[test]
fn avr_sbci_spec_validates() {
    let errors = spec_validator::validate(&AVR_SBCI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sbci_runner_512_cases() {
    // 4 init_CZ polarities × 128 register/K samples → 512 cases give
    // substantial polarity coverage on both pre.C (sub-with-borrow input)
    // and pre.Z (the "Z preserved when result == 0" semantics).
    run_with(&AVR_SBCI, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_SBCI should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 32 — AVR conditional-skip family (CPSE / SBRC / SBRS)
// ---------------------------------------------------------------------------
//
// Skip specs are unique in that PC advance depends on the next
// instruction's word count. The setup helper writes either a NOP
// (1-word filler) or JMP (2-word filler) at flash[2..] based on the
// `next_word_count` env operand, and the execute adapter
// (`avr_execute_skip`) decodes that filler to derive the post-skip PC.
//
// Coverage rationale:
// - 512 cases exercise the 2 (next_word_count) × random-pre polarities,
//   giving substantial coverage of both 1-word and 2-word skip targets.
// - Targeted "always-taken" / "always-not-taken" sweeps are added for
//   CPSE (alias d == r forces taken; distinct registers exercise both
//   branches stochastically).

#[test]
fn avr_cpse_spec_validates() {
    let errors = spec_validator::validate(&AVR_CPSE);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_cpse_runner_512_cases() {
    run_with(&AVR_CPSE, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_CPSE should pass 512 random iterations");
}

#[test]
fn avr_sbrc_spec_validates() {
    let errors = spec_validator::validate(&AVR_SBRC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sbrc_runner_512_cases() {
    run_with(&AVR_SBRC, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_SBRC should pass 512 random iterations");
}

#[test]
fn avr_sbrs_spec_validates() {
    let errors = spec_validator::validate(&AVR_SBRS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sbrs_runner_512_cases() {
    run_with(&AVR_SBRS, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_SBRS should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 33 — AVR 16-bit word-pair arithmetic (ADIW / SBIW)
// ---------------------------------------------------------------------------
//
// Both restrict the destination pair to {R25:R24, R27:R26, R29:R28,
// R31:R30}, encoded via 2-bit `d_raw` (=actual_low_reg / 2 - 12). 6-bit
// unsigned immediate K ∈ 0..63. 256 cases sweep all 4 pair selectors ×
// random K and pre-state pair value.

#[test]
fn avr_adiw_spec_validates() {
    let errors = spec_validator::validate(&AVR_ADIW);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_adiw_runner_256_cases() {
    run_with(&AVR_ADIW, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ADIW should pass 256 random iterations");
}

/// ADIW preserves H, T, I. Sweep individual flag polarities so the
/// "unchanged" properties have to actually verify rather than passing
/// trivially against the default zero-SREG state.
#[test]
fn avr_adiw_preserves_h_t_i_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_H, SREG_I, SREG_T};
    for flag in [SREG_H, SREG_T, SREG_I] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(flag, true);
            s
        };
        run_with(&AVR_ADIW, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_ADIW failed with only SREG bit {} set: {} ({})",
                flag, e.property_name, e.detail
            )
        });
    }
}

#[test]
fn avr_sbiw_spec_validates() {
    let errors = spec_validator::validate(&AVR_SBIW);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sbiw_runner_256_cases() {
    run_with(&AVR_SBIW, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_SBIW should pass 256 random iterations");
}

#[test]
fn avr_sbiw_preserves_h_t_i_from_arbitrary_initial_flags() {
    use essiun_atmega328p::cpu::state::{SREG_H, SREG_I, SREG_T};
    for flag in [SREG_H, SREG_T, SREG_I] {
        let init = move || {
            let mut s = AvrTestState::new();
            s.cpu.set_flag(flag, true);
            s
        };
        run_with(&AVR_SBIW, RunConfig { cases: 64 }, init).unwrap_or_else(|e| {
            panic!(
                "AVR_SBIW failed with only SREG bit {} set: {} ({})",
                flag, e.property_name, e.detail
            )
        });
    }
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 34 — AVR conditional branches (BRBS / BRBC)
// ---------------------------------------------------------------------------
//
// 512 cases sweep the full operand domain: 8 SREG bits × 128 signed
// offsets × random init_sreg polarities. The named aliases (BREQ,
// BRNE, BRCS, BRCC, BRMI, BRPL, BRVS, BRVC, BRGE, BRLT, BRSH, BRLO,
// BRHS, BRHC, BRTS, BRTC, BRIE, BRID) are bit-pattern identical to
// BRBS/BRBC with `s` fixed by the assembler, so they're implicitly
// covered.

#[test]
fn avr_brbs_spec_validates() {
    let errors = spec_validator::validate(&AVR_BRBS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_brbs_runner_512_cases() {
    run_with(&AVR_BRBS, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_BRBS should pass 512 random iterations");
}

#[test]
fn avr_brbc_spec_validates() {
    let errors = spec_validator::validate(&AVR_BRBC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_brbc_runner_512_cases() {
    run_with(&AVR_BRBC, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_BRBC should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 35 — AVR pointer load/store, X-register family
// ---------------------------------------------------------------------------
//
// First AVR specs that touch the data bus. The pointer-aware execute
// adapter (`avr_execute_pointer`) seeds the SRAM window from the test
// state pre-execute and reads it back post-execute, so properties can
// observe memory in the `AvrTestState::sram_window` slice directly.
//
// 256 cases sweep d ∈ 0..25 × init_ptr_offset ∈ 0..62 × init_mem_seed ×
// init_Rd. The encoded register operand is bound to 0..25 to keep it
// disjoint from the X-pair (R26/R27); aliased forms are deferred.

#[test]
fn avr_ld_x_spec_validates() {
    let errors = spec_validator::validate(&AVR_LD_X);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ld_x_runner_256_cases() {
    run_with(&AVR_LD_X, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LD_X should pass 256 random iterations");
}

#[test]
fn avr_ld_x_inc_spec_validates() {
    let errors = spec_validator::validate(&AVR_LD_X_INC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ld_x_inc_runner_256_cases() {
    run_with(&AVR_LD_X_INC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LD_X_INC should pass 256 random iterations");
}

#[test]
fn avr_ld_x_dec_spec_validates() {
    let errors = spec_validator::validate(&AVR_LD_X_DEC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ld_x_dec_runner_256_cases() {
    run_with(&AVR_LD_X_DEC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LD_X_DEC should pass 256 random iterations");
}

#[test]
fn avr_st_x_spec_validates() {
    let errors = spec_validator::validate(&AVR_ST_X);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_st_x_runner_256_cases() {
    run_with(&AVR_ST_X, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ST_X should pass 256 random iterations");
}

#[test]
fn avr_st_x_inc_spec_validates() {
    let errors = spec_validator::validate(&AVR_ST_X_INC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_st_x_inc_runner_256_cases() {
    run_with(&AVR_ST_X_INC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ST_X_INC should pass 256 random iterations");
}

#[test]
fn avr_st_x_dec_spec_validates() {
    let errors = spec_validator::validate(&AVR_ST_X_DEC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_st_x_dec_runner_256_cases() {
    run_with(&AVR_ST_X_DEC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ST_X_DEC should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 36 — AVR pointer load/store, Y/Z register families
// ---------------------------------------------------------------------------
//
// 8 specs (LD/ST Y+/-Y, LD/ST Z+/-Z) reuse the SRAM window fixture
// and pointer-aware execute adapter from the X family. AVR has no
// basic LD Rd, Y / Z encodings in this form — those use LDD/STD with
// q=0 and are deferred. 256 cases each.

#[test]
fn avr_ld_y_inc_spec_validates() {
    let errors = spec_validator::validate(&AVR_LD_Y_INC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ld_y_inc_runner_256_cases() {
    run_with(&AVR_LD_Y_INC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LD_Y_INC should pass 256 random iterations");
}

#[test]
fn avr_ld_y_dec_spec_validates() {
    let errors = spec_validator::validate(&AVR_LD_Y_DEC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ld_y_dec_runner_256_cases() {
    run_with(&AVR_LD_Y_DEC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LD_Y_DEC should pass 256 random iterations");
}

#[test]
fn avr_st_y_inc_spec_validates() {
    let errors = spec_validator::validate(&AVR_ST_Y_INC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_st_y_inc_runner_256_cases() {
    run_with(&AVR_ST_Y_INC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ST_Y_INC should pass 256 random iterations");
}

#[test]
fn avr_st_y_dec_spec_validates() {
    let errors = spec_validator::validate(&AVR_ST_Y_DEC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_st_y_dec_runner_256_cases() {
    run_with(&AVR_ST_Y_DEC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ST_Y_DEC should pass 256 random iterations");
}

#[test]
fn avr_ld_z_inc_spec_validates() {
    let errors = spec_validator::validate(&AVR_LD_Z_INC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ld_z_inc_runner_256_cases() {
    run_with(&AVR_LD_Z_INC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LD_Z_INC should pass 256 random iterations");
}

#[test]
fn avr_ld_z_dec_spec_validates() {
    let errors = spec_validator::validate(&AVR_LD_Z_DEC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ld_z_dec_runner_256_cases() {
    run_with(&AVR_LD_Z_DEC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LD_Z_DEC should pass 256 random iterations");
}

#[test]
fn avr_st_z_inc_spec_validates() {
    let errors = spec_validator::validate(&AVR_ST_Z_INC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_st_z_inc_runner_256_cases() {
    run_with(&AVR_ST_Z_INC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ST_Z_INC should pass 256 random iterations");
}

#[test]
fn avr_st_z_dec_spec_validates() {
    let errors = spec_validator::validate(&AVR_ST_Z_DEC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_st_z_dec_runner_256_cases() {
    run_with(&AVR_ST_Z_DEC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ST_Z_DEC should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 37 — LDD / STD with displacement (4 specs)
// ---------------------------------------------------------------------------
//
// Completes the AVR pointer LD/ST coverage by adding the `q`-displaced
// variants. Encoding `10q0_qq_x_ddddd_y_qqq` with q split across 3
// bit ranges. q=0 also subsumes the basic `LD Rd, Y` / `LD Rd, Z` /
// `ST Y, Rr` / `ST Z, Rr` mnemonics that the inc/dec encoding form
// omits, so the LDD/STD specs effectively cover those forms too.
//
// 256 cases sweep d × q × init_ptr_offset × init_mem_seed × init_Rd
// against the 128-byte sram_window enlarged this step.

#[test]
fn avr_ldd_y_spec_validates() {
    let errors = spec_validator::validate(&AVR_LDD_Y);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ldd_y_runner_256_cases() {
    run_with(&AVR_LDD_Y, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LDD_Y should pass 256 random iterations");
}

#[test]
fn avr_ldd_z_spec_validates() {
    let errors = spec_validator::validate(&AVR_LDD_Z);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ldd_z_runner_256_cases() {
    run_with(&AVR_LDD_Z, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LDD_Z should pass 256 random iterations");
}

#[test]
fn avr_std_y_spec_validates() {
    let errors = spec_validator::validate(&AVR_STD_Y);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_std_y_runner_256_cases() {
    run_with(&AVR_STD_Y, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_STD_Y should pass 256 random iterations");
}

#[test]
fn avr_std_z_spec_validates() {
    let errors = spec_validator::validate(&AVR_STD_Z);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_std_z_runner_256_cases() {
    run_with(&AVR_STD_Z, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_STD_Z should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 38 — LDS / STS (32-bit absolute address, 2-word)
// ---------------------------------------------------------------------------
//
// First AVR specs with width=4. The encoding's u32 base packs both
// halves: word2 is the addr operand (high u16), word1 is the opcode +
// d/r register (low u16). 256 cases sweep d × k × init_mem_seed ×
// init_Rd. PC advances by 4 bytes (2 words).

#[test]
fn avr_lds_spec_validates() {
    let errors = spec_validator::validate(&AVR_LDS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_lds_runner_256_cases() {
    run_with(&AVR_LDS, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LDS should pass 256 random iterations");
}

#[test]
fn avr_sts_spec_validates() {
    let errors = spec_validator::validate(&AVR_STS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sts_runner_256_cases() {
    run_with(&AVR_STS, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_STS should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 39 — AVR PUSH / POP
// ---------------------------------------------------------------------------
//
// First AVR specs to mutate SP. PUSH writes MEM[SP] then SP--. POP
// does SP++ then reads MEM[SP] (so the addressed byte is at pre.SP+1).
// 256 cases sweep reg × sp_offset × init_mem_seed × init_Rd.

#[test]
fn avr_push_spec_validates() {
    let errors = spec_validator::validate(&AVR_PUSH);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_push_runner_256_cases() {
    run_with(&AVR_PUSH, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_PUSH should pass 256 random iterations");
}

#[test]
fn avr_pop_spec_validates() {
    let errors = spec_validator::validate(&AVR_POP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_pop_runner_256_cases() {
    run_with(&AVR_POP, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_POP should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 40 — AVR RJMP / RCALL (unconditional relative branch/call)
// ---------------------------------------------------------------------------
//
// 12-bit signed PC-relative offset. RCALL additionally pushes the
// 2-byte return address (high then low) to the stack before
// branching. 256 cases sweep k × init_sreg × (RCALL: sp_offset +
// init_mem_seed).

#[test]
fn avr_rjmp_spec_validates() {
    let errors = spec_validator::validate(&AVR_RJMP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_rjmp_runner_256_cases() {
    run_with(&AVR_RJMP, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_RJMP should pass 256 random iterations");
}

#[test]
fn avr_rcall_spec_validates() {
    let errors = spec_validator::validate(&AVR_RCALL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_rcall_runner_256_cases() {
    run_with(&AVR_RCALL, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_RCALL should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 41 — AVR no-operand control flow (RET / RETI / IJMP / ICALL)
// ---------------------------------------------------------------------------
//
// All four are 16-bit, no encoded operands. RET/RETI pop a return PC
// from the stack; IJMP/ICALL jump to Z. ICALL additionally pushes the
// return PC. RETI sets SREG.I = 1 in addition to the pop.
// 256 cases each; sweep covers stack-resident return PC values and Z
// values (16-bit) respectively.

#[test]
fn avr_ret_spec_validates() {
    let errors = spec_validator::validate(&AVR_RET);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ret_runner_256_cases() {
    run_with(&AVR_RET, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_RET should pass 256 random iterations");
}

#[test]
fn avr_reti_spec_validates() {
    let errors = spec_validator::validate(&AVR_RETI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_reti_runner_256_cases() {
    run_with(&AVR_RETI, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_RETI should pass 256 random iterations");
}

#[test]
fn avr_ijmp_spec_validates() {
    let errors = spec_validator::validate(&AVR_IJMP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_ijmp_runner_256_cases() {
    run_with(&AVR_IJMP, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_IJMP should pass 256 random iterations");
}

#[test]
fn avr_icall_spec_validates() {
    let errors = spec_validator::validate(&AVR_ICALL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_icall_runner_256_cases() {
    run_with(&AVR_ICALL, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_ICALL should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 42 — AVR CALL / JMP (22-bit absolute, 2-word)
// ---------------------------------------------------------------------------
//
// 22-bit absolute address split: word1[8:4] = k[21:17], word1[0] =
// k[16], word2 = k[15:0]. CALL additionally pushes (PC + 2) before
// branching. 256 cases each.

#[test]
fn avr_jmp_spec_validates() {
    let errors = spec_validator::validate(&AVR_JMP);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_jmp_runner_256_cases() {
    run_with(&AVR_JMP, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_JMP should pass 256 random iterations");
}

#[test]
fn avr_call_spec_validates() {
    let errors = spec_validator::validate(&AVR_CALL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_call_runner_256_cases() {
    run_with(&AVR_CALL, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_CALL should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 43 — AVR MOVW + bit-manipulation primitives (5 specs)
// ---------------------------------------------------------------------------
//
// MOVW: 16-bit register-pair copy (encoding `0000 0001 dddd rrrr`,
// d/r encoded as actual_reg/2). 256 cases sweep all 16 dst pairs ×
// 16 src pairs × 16-bit init_dst × init_src.
//
// BSET/BCLR: SREG single-bit set/clear. 256 cases sweep s ∈ 0..7 ×
// init_sreg ∈ 0..0xFF.
//
// BLD/BST: bit copy between SREG.T and Rd[b]. 256 cases sweep d × b
// × init_Rd × init_sreg.

#[test]
fn avr_movw_spec_validates() {
    let errors = spec_validator::validate(&AVR_MOVW);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_movw_runner_256_cases() {
    run_with(&AVR_MOVW, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_MOVW should pass 256 random iterations");
}

#[test]
fn avr_bset_spec_validates() {
    let errors = spec_validator::validate(&AVR_BSET);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_bset_runner_256_cases() {
    run_with(&AVR_BSET, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_BSET should pass 256 random iterations");
}

#[test]
fn avr_bclr_spec_validates() {
    let errors = spec_validator::validate(&AVR_BCLR);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_bclr_runner_256_cases() {
    run_with(&AVR_BCLR, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_BCLR should pass 256 random iterations");
}

#[test]
fn avr_bld_spec_validates() {
    let errors = spec_validator::validate(&AVR_BLD);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_bld_runner_256_cases() {
    run_with(&AVR_BLD, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_BLD should pass 256 random iterations");
}

#[test]
fn avr_bst_spec_validates() {
    let errors = spec_validator::validate(&AVR_BST);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_bst_runner_256_cases() {
    run_with(&AVR_BST, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_BST should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 44 — AVR LPM family (3 specs)
// ---------------------------------------------------------------------------
//
// Read from program memory (`state.flash`). LPM (no-arg) writes R0;
// LPM Rd, Z writes Rd; LPM Rd, Z+ writes Rd and post-increments Z.
// 256 cases sweep init_z ∈ 0..=15 × init_flash_seed × init_sreg
// (×d for the register forms).

#[test]
fn avr_lpm_spec_validates() {
    let errors = spec_validator::validate(&AVR_LPM);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_lpm_runner_256_cases() {
    run_with(&AVR_LPM, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LPM should pass 256 random iterations");
}

#[test]
fn avr_lpmz_spec_validates() {
    let errors = spec_validator::validate(&AVR_LPMZ);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_lpmz_runner_256_cases() {
    run_with(&AVR_LPMZ, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LPMZ should pass 256 random iterations");
}

#[test]
fn avr_lpmzinc_spec_validates() {
    let errors = spec_validator::validate(&AVR_LPMZINC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_lpmzinc_runner_256_cases() {
    run_with(&AVR_LPMZINC, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_LPMZINC should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 45 — AVR IN / OUT (2 specs)
// ---------------------------------------------------------------------------
//
// First specs to use the new I/O register window. IN sweeps full A
// range 0..=63; OUT excludes A ∈ {3, 6, 9} (PINx) by restricting to
// A ∈ 16..=63 — the bus's PINx interception path would defeat the
// "io_window[a] = pre.Rr" property otherwise.

#[test]
fn avr_in_spec_validates() {
    let errors = spec_validator::validate(&AVR_IN);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_in_runner_256_cases() {
    run_with(&AVR_IN, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_IN should pass 256 random iterations");
}

#[test]
fn avr_out_spec_validates() {
    let errors = spec_validator::validate(&AVR_OUT);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_out_runner_256_cases() {
    run_with(&AVR_OUT, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_OUT should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 46 — AVR CBI / SBI (2 specs)
// ---------------------------------------------------------------------------
//
// I/O register single-bit clear/set, lower I/O space (A 0..=31).
// PINx excluded via A range 16..=31. SPL/SPH/SREG are at data
// 0x5D..=0x5F, beyond CBI/SBI's reachable A range, so the IN/OUT
// system-mirror exclusion does not apply here.

#[test]
fn avr_cbi_spec_validates() {
    let errors = spec_validator::validate(&AVR_CBI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_cbi_runner_256_cases() {
    run_with(&AVR_CBI, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_CBI should pass 256 random iterations");
}

#[test]
fn avr_sbi_spec_validates() {
    let errors = spec_validator::validate(&AVR_SBI);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sbi_runner_256_cases() {
    run_with(&AVR_SBI, RunConfig { cases: 256 }, AvrTestState::new)
        .expect("AVR_SBI should pass 256 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 47 — AVR SBIC / SBIS (skip if I/O bit clear/set)
// ---------------------------------------------------------------------------
//
// Combines the skip framework (Step 32) with the I/O framework
// (Step 45). 512 cases each — 2 (next_word_count) × 256 random
// (a, b, init_io_value, init_sreg) — exercising both 1-word and
// 2-word skip filler widths and both taken and not-taken paths.

#[test]
fn avr_sbic_spec_validates() {
    let errors = spec_validator::validate(&AVR_SBIC);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sbic_runner_512_cases() {
    run_with(&AVR_SBIC, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_SBIC should pass 512 random iterations");
}

#[test]
fn avr_sbis_spec_validates() {
    let errors = spec_validator::validate(&AVR_SBIS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_sbis_runner_512_cases() {
    run_with(&AVR_SBIS, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_SBIS should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 57 — AVR MUL Rd, Rr (8x8 → 16-bit unsigned, R1:R0)
// ---------------------------------------------------------------------------
//
// First AVR spec with an *implicit* destination pair (R1:R0). Rd and Rr
// are bound to 2..=31 to keep them disjoint from the result registers;
// 256 cases × 30 d-values × 30 r-values × 256-byte init range covers
// the multiplication table densely.

#[test]
fn avr_mul_spec_validates() {
    let errors = spec_validator::validate(&AVR_MUL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_mul_runner_512_cases() {
    // 512 cases give substantial coverage of the (Rd, Rr) byte
    // product space and both C/Z flag polarities.
    run_with(&AVR_MUL, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_MUL should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 58 — AVR MULS Rd, Rr (signed × signed → 16-bit, R1:R0)
// ---------------------------------------------------------------------------
//
// Both Rd and Rr are constrained to R16..R31 by the encoding (4-bit
// raw fields with implicit +16 offset). Signed semantics: both
// operands sign-extended to i16 before multiplication.

#[test]
fn avr_muls_spec_validates() {
    let errors = spec_validator::validate(&AVR_MULS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_muls_runner_512_cases() {
    run_with(&AVR_MULS, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_MULS should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 59 — AVR MULSU Rd, Rr (signed × unsigned → 16-bit, R1:R0)
// ---------------------------------------------------------------------------
//
// Both Rd and Rr ∈ R16..R23 (3-bit fields). Rd is treated as i8,
// Rr as u8. 256 cases sufficient given the smaller operand domain
// (8 d-values × 8 r-values × 256 init-values).

#[test]
fn avr_mulsu_spec_validates() {
    let errors = spec_validator::validate(&AVR_MULSU);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_mulsu_runner_512_cases() {
    run_with(&AVR_MULSU, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_MULSU should pass 512 random iterations");
}

// ---------------------------------------------------------------------------
// Phase S-2 Step 60 — AVR FMUL / FMULS / FMULSU (fractional × 3 variants)
// ---------------------------------------------------------------------------
//
// Same operand domain as MULSU (R16..R23 × R16..R23) but with a 1-bit
// left shift of the underlying multiplication result. C reflects the
// pre-shift bit 15; Z reflects the post-shift result.

#[test]
fn avr_fmul_spec_validates() {
    let errors = spec_validator::validate(&AVR_FMUL);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_fmul_runner_512_cases() {
    run_with(&AVR_FMUL, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_FMUL should pass 512 random iterations");
}

#[test]
fn avr_fmuls_spec_validates() {
    let errors = spec_validator::validate(&AVR_FMULS);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_fmuls_runner_512_cases() {
    run_with(&AVR_FMULS, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_FMULS should pass 512 random iterations");
}

#[test]
fn avr_fmulsu_spec_validates() {
    let errors = spec_validator::validate(&AVR_FMULSU);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn avr_fmulsu_runner_512_cases() {
    run_with(&AVR_FMULSU, RunConfig { cases: 512 }, AvrTestState::new)
        .expect("AVR_FMULSU should pass 512 random iterations");
}
