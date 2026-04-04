//! Property-based tests for CPU subsystem: decoder, ALU/shift instructions, HW divider.

use proptest::prelude::*;

// === Decoder: any u16 should produce a valid DecodedInsn or Undefined ===

mod decoder {
    use super::*;
    use essiun_rp2040::cpu::decode::{DecodedInsn, decode, is_32bit_prefix};

    proptest! {
        #[test]
        fn any_u16_decodes_without_panic(hw in any::<u16>()) {
            if !is_32bit_prefix(hw) {
                let result = decode(hw, None);
                prop_assert!(result.is_ok(), "16-bit decode should always succeed: {:?}", result);
            }
        }

        #[test]
        fn any_32bit_decodes_without_panic(hw1 in 0xE800u16..=0xFFFFu16, hw2 in any::<u16>()) {
            if is_32bit_prefix(hw1) {
                let result = decode(hw1, Some(hw2));
                prop_assert!(result.is_ok(), "32-bit decode should always succeed: {:?}", result);
            }
        }

        #[test]
        fn instruction_width_is_valid(hw in any::<u16>()) {
            if !is_32bit_prefix(hw) {
                let insn = decode(hw, None).unwrap();
                let w = insn.width();
                prop_assert!(w == 2 || w == 4, "width must be 2 or 4, got {}", w);
                // 16-bit instructions should have width 2
                match insn {
                    DecodedInsn::Bl { .. } | DecodedInsn::Mrs { .. } | DecodedInsn::Msr { .. }
                    | DecodedInsn::Dmb | DecodedInsn::Dsb | DecodedInsn::Isb => {
                        // These are 32-bit, shouldn't appear from 16-bit decode
                        prop_assert!(false, "32-bit insn from 16-bit decode");
                    }
                    _ => prop_assert_eq!(w, 2),
                }
            }
        }
    }
}

// === HW Divider: quotient * divisor + remainder == dividend ===

mod hw_divider {
    use super::*;
    use essiun_rp2040::sio::Sio;

    proptest! {
        #[test]
        fn unsigned_div_identity(dividend in any::<u32>(), divisor in 1u32..=u32::MAX) {
            let mut sio = Sio::new();
            sio.write(0, 0x060, dividend);
            sio.write(0, 0x064, divisor);
            let q = sio.read(0, 0x070);
            let r = sio.read(0, 0x074);
            prop_assert_eq!(
                q.wrapping_mul(divisor).wrapping_add(r),
                dividend,
                "dividend={}, divisor={}, q={}, r={}", dividend, divisor, q, r
            );
            // remainder < divisor
            prop_assert!(r < divisor, "remainder {} >= divisor {}", r, divisor);
        }

        #[test]
        fn signed_div_identity(dividend in any::<i32>(), divisor in prop::num::i32::ANY.prop_filter("non-zero", |&d| d != 0)) {
            let mut sio = Sio::new();
            sio.write(0, 0x068, dividend as u32);
            sio.write(0, 0x06C, divisor as u32);
            let q = sio.read(0, 0x070) as i32;
            let r = sio.read(0, 0x074) as i32;
            // Skip i32::MIN / -1 which wraps in Rust
            if !(dividend == i32::MIN && divisor == -1) {
                prop_assert_eq!(
                    q.wrapping_mul(divisor).wrapping_add(r),
                    dividend,
                    "dividend={}, divisor={}, q={}, r={}", dividend, divisor, q, r
                );
            }
        }

        #[test]
        fn unsigned_div_by_zero(dividend in any::<u32>()) {
            let mut sio = Sio::new();
            sio.write(0, 0x060, dividend);
            sio.write(0, 0x064, 0);
            prop_assert_eq!(sio.read(0, 0x070), 0xFFFFFFFF);
            prop_assert_eq!(sio.read(0, 0x074), dividend);
        }

        #[test]
        fn csr_ready_always_set(dividend in any::<u32>(), divisor in any::<u32>()) {
            let mut sio = Sio::new();
            sio.write(0, 0x060, dividend);
            sio.write(0, 0x064, divisor);
            let csr = sio.read(0, 0x078);
            prop_assert_eq!(csr & 1, 1, "READY bit must always be 1");
        }
    }
}

// === CPU ALU/shift instruction semantics ===

mod cpu_alu {
    use super::*;
    use essiun_core::bus::MockBus;
    use essiun_rp2040::cpu::execute::execute_one;
    use essiun_rp2040::cpu::state::{CpuState, Registers};

    const PC: u32 = 0x20000000;

    fn run_one(instruction: u16, state: &mut CpuState, bus: &mut MockBus) {
        bus.load(state.pc, &instruction.to_le_bytes());
        execute_one(state, bus, &()).unwrap();
    }

    fn make() -> (CpuState, MockBus) {
        let bus = MockBus::new(0x20000000, 0x10000);
        let state = CpuState {
            reg: Registers {
                pc: PC,
                sp_main: 0x20040000,
                ..Default::default()
            },
            ..Default::default()
        };
        (state, bus)
    }

    /// Reference: add_with_carry(a, b, carry_in)
    /// Returns (result, carry_out, overflow)
    fn ref_adc(a: u32, b: u32, c: bool) -> (u32, bool, bool) {
        let sum = a as u64 + b as u64 + c as u64;
        let result = sum as u32;
        let carry = sum > 0xFFFF_FFFF;
        let overflow = ((a ^ result) & (b ^ result)) >> 31 != 0;
        (result, carry, overflow)
    }

    fn ref_nz(result: u32) -> (bool, bool) {
        (result >> 31 != 0, result == 0)
    }

    // --- ADDS Rd, Rn, Rm (3-register) ---
    // Encoding: 0001100 Rm(3) Rn(3) Rd(3)
    fn encode_adds_reg3(rd: u8, rn: u8, rm: u8) -> u16 {
        0x1800 | ((rm as u16 & 7) << 6) | ((rn as u16 & 7) << 3) | (rd as u16 & 7)
    }

    // --- SUBS Rd, Rn, Rm (3-register) ---
    // Encoding: 0001101 Rm(3) Rn(3) Rd(3)
    fn encode_subs_reg3(rd: u8, rn: u8, rm: u8) -> u16 {
        0x1A00 | ((rm as u16 & 7) << 6) | ((rn as u16 & 7) << 3) | (rd as u16 & 7)
    }

    // --- ADCS Rdn, Rm ---
    // Encoding: 0100000101 Rm(3) Rdn(3)
    fn encode_adcs(rdn: u8, rm: u8) -> u16 {
        0x4140 | ((rm as u16 & 7) << 3) | (rdn as u16 & 7)
    }

    // --- SBCS Rdn, Rm ---
    // Encoding: 0100000110 Rm(3) Rdn(3)
    fn encode_sbcs(rdn: u8, rm: u8) -> u16 {
        0x4180 | ((rm as u16 & 7) << 3) | (rdn as u16 & 7)
    }

    // --- LSLS Rd, Rm, #imm5 ---
    // Encoding: 00000 imm5(5) Rm(3) Rd(3)
    fn encode_lsls_imm(rd: u8, rm: u8, imm5: u8) -> u16 {
        ((imm5 as u16 & 0x1F) << 6) | ((rm as u16 & 7) << 3) | (rd as u16 & 7)
    }

    // --- LSRS Rd, Rm, #imm5 ---
    // Encoding: 00001 imm5(5) Rm(3) Rd(3)
    fn encode_lsrs_imm(rd: u8, rm: u8, imm5: u8) -> u16 {
        0x0800 | ((imm5 as u16 & 0x1F) << 6) | ((rm as u16 & 7) << 3) | (rd as u16 & 7)
    }

    // --- ASRS Rd, Rm, #imm5 ---
    // Encoding: 00010 imm5(5) Rm(3) Rd(3)
    fn encode_asrs_imm(rd: u8, rm: u8, imm5: u8) -> u16 {
        0x1000 | ((imm5 as u16 & 0x1F) << 6) | ((rm as u16 & 7) << 3) | (rd as u16 & 7)
    }

    // --- ANDS Rdn, Rm ---
    fn encode_ands(rdn: u8, rm: u8) -> u16 {
        0x4000 | ((rm as u16 & 7) << 3) | (rdn as u16 & 7)
    }

    // --- EORS Rdn, Rm ---
    fn encode_eors(rdn: u8, rm: u8) -> u16 {
        0x4040 | ((rm as u16 & 7) << 3) | (rdn as u16 & 7)
    }

    // --- ORRS Rdn, Rm ---
    fn encode_orrs(rdn: u8, rm: u8) -> u16 {
        0x4300 | ((rm as u16 & 7) << 3) | (rdn as u16 & 7)
    }

    // --- RSBS Rd, Rn, #0 (NEG) ---
    fn encode_rsbs(rd: u8, rn: u8) -> u16 {
        0x4240 | ((rn as u16 & 7) << 3) | (rd as u16 & 7)
    }

    // --- MULS Rdm, Rn ---
    fn encode_muls(rdm: u8, rn: u8) -> u16 {
        0x4340 | ((rn as u16 & 7) << 3) | (rdm as u16 & 7)
    }

    proptest! {
        #[test]
        fn adds_reg3_result_and_flags(a in any::<u32>(), b in any::<u32>()) {
            let (mut state, mut bus) = make();
            state.r[1] = a;
            state.r[2] = b;
            run_one(encode_adds_reg3(0, 1, 2), &mut state, &mut bus);

            let (expected, carry, overflow) = ref_adc(a, b, false);
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "ADDS result: {} + {}", a, b);
            prop_assert_eq!(state.apsr.n, n, "N flag");
            prop_assert_eq!(state.apsr.z, z, "Z flag");
            prop_assert_eq!(state.apsr.c, carry, "C flag: {} + {}", a, b);
            prop_assert_eq!(state.apsr.v, overflow, "V flag: {} + {}", a, b);
        }

        #[test]
        fn subs_reg3_result_and_flags(a in any::<u32>(), b in any::<u32>()) {
            let (mut state, mut bus) = make();
            state.r[1] = a;
            state.r[2] = b;
            run_one(encode_subs_reg3(0, 1, 2), &mut state, &mut bus);

            let (expected, carry, overflow) = ref_adc(a, !b, true);
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "SUBS result: {} - {}", a, b);
            prop_assert_eq!(state.apsr.n, n, "N flag");
            prop_assert_eq!(state.apsr.z, z, "Z flag");
            prop_assert_eq!(state.apsr.c, carry, "C flag");
            prop_assert_eq!(state.apsr.v, overflow, "V flag");
        }

        #[test]
        fn adcs_result_and_flags(a in any::<u32>(), b in any::<u32>(), carry_in in any::<bool>()) {
            let (mut state, mut bus) = make();
            state.r[0] = a;
            state.r[1] = b;
            state.apsr.c = carry_in;
            run_one(encode_adcs(0, 1), &mut state, &mut bus);

            let (expected, carry, overflow) = ref_adc(a, b, carry_in);
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "ADCS result");
            prop_assert_eq!(state.apsr.n, n, "N flag");
            prop_assert_eq!(state.apsr.z, z, "Z flag");
            prop_assert_eq!(state.apsr.c, carry, "C flag");
            prop_assert_eq!(state.apsr.v, overflow, "V flag");
        }

        #[test]
        fn sbcs_result_and_flags(a in any::<u32>(), b in any::<u32>(), carry_in in any::<bool>()) {
            let (mut state, mut bus) = make();
            state.r[0] = a;
            state.r[1] = b;
            state.apsr.c = carry_in;
            run_one(encode_sbcs(0, 1), &mut state, &mut bus);

            // SBC: Rd = Rn + NOT(Rm) + C
            let (expected, carry, overflow) = ref_adc(a, !b, carry_in);
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "SBCS result");
            prop_assert_eq!(state.apsr.n, n, "N flag");
            prop_assert_eq!(state.apsr.z, z, "Z flag");
            prop_assert_eq!(state.apsr.c, carry, "C flag");
            prop_assert_eq!(state.apsr.v, overflow, "V flag");
        }

        #[test]
        fn rsbs_neg_result_and_flags(a in any::<u32>()) {
            let (mut state, mut bus) = make();
            state.r[1] = a;
            run_one(encode_rsbs(0, 1), &mut state, &mut bus);

            // NEG: Rd = 0 - Rn = AddWithCarry(0, NOT(Rn), 1)
            let (expected, carry, overflow) = ref_adc(0, !a, true);
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "NEG result for {}", a);
            prop_assert_eq!(state.apsr.n, n);
            prop_assert_eq!(state.apsr.z, z);
            prop_assert_eq!(state.apsr.c, carry);
            prop_assert_eq!(state.apsr.v, overflow);
        }

        #[test]
        fn muls_result_and_nz(a in any::<u32>(), b in any::<u32>()) {
            let (mut state, mut bus) = make();
            state.r[0] = a;
            state.r[1] = b;
            run_one(encode_muls(0, 1), &mut state, &mut bus);

            let expected = a.wrapping_mul(b);
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "MUL result");
            prop_assert_eq!(state.apsr.n, n);
            prop_assert_eq!(state.apsr.z, z);
        }

        #[test]
        fn lsls_imm_result_and_flags(
            value in any::<u32>(),
            imm5 in 0u8..=31,
            old_carry in any::<bool>(),
        ) {
            let (mut state, mut bus) = make();
            state.r[1] = value;
            state.apsr.c = old_carry;
            run_one(encode_lsls_imm(0, 1, imm5), &mut state, &mut bus);

            let (expected, expected_carry) = if imm5 == 0 {
                (value, old_carry) // shift by 0: C unchanged
            } else {
                let result = value << imm5;
                let carry = (value >> (32 - imm5)) & 1 != 0;
                (result, carry)
            };
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "LSLS #{} result", imm5);
            prop_assert_eq!(state.apsr.n, n);
            prop_assert_eq!(state.apsr.z, z);
            prop_assert_eq!(state.apsr.c, expected_carry, "C flag for LSLS #{}", imm5);
        }

        #[test]
        fn lsrs_imm_result_and_flags(value in any::<u32>(), imm5 in 1u8..=31) {
            // imm5=0 encodes as shift-by-32, tested separately
            let (mut state, mut bus) = make();
            state.r[1] = value;
            run_one(encode_lsrs_imm(0, 1, imm5), &mut state, &mut bus);

            let expected = value >> imm5;
            let carry = (value >> (imm5 - 1)) & 1 != 0;
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "LSRS #{} result", imm5);
            prop_assert_eq!(state.apsr.n, n);
            prop_assert_eq!(state.apsr.z, z);
            prop_assert_eq!(state.apsr.c, carry);
        }

        #[test]
        fn lsrs_imm_zero_means_32(value in any::<u32>()) {
            // LSRS Rd, Rm, #0 encodes as shift-by-32
            let (mut state, mut bus) = make();
            state.r[1] = value;
            run_one(encode_lsrs_imm(0, 1, 0), &mut state, &mut bus);

            let carry = value >> 31 != 0;
            prop_assert_eq!(state.r[0], 0, "LSRS #32 result");
            prop_assert!(state.apsr.z);
            prop_assert!(!state.apsr.n);
            prop_assert_eq!(state.apsr.c, carry);
        }

        #[test]
        fn asrs_imm_result_and_flags(value in any::<u32>(), imm5 in 1u8..=31) {
            let (mut state, mut bus) = make();
            state.r[1] = value;
            run_one(encode_asrs_imm(0, 1, imm5), &mut state, &mut bus);

            let expected = ((value as i32) >> imm5) as u32;
            let carry = (value >> (imm5 - 1)) & 1 != 0;
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected, "ASRS #{} result", imm5);
            prop_assert_eq!(state.apsr.n, n);
            prop_assert_eq!(state.apsr.z, z);
            prop_assert_eq!(state.apsr.c, carry);
        }

        #[test]
        fn asrs_imm_zero_means_32(value in any::<u32>()) {
            let (mut state, mut bus) = make();
            state.r[1] = value;
            run_one(encode_asrs_imm(0, 1, 0), &mut state, &mut bus);

            let sign = value >> 31 != 0;
            let expected = if sign { 0xFFFF_FFFF } else { 0 };
            prop_assert_eq!(state.r[0], expected, "ASRS #32 result");
            prop_assert_eq!(state.apsr.c, sign);
        }

        #[test]
        fn ands_result_and_flags(a in any::<u32>(), b in any::<u32>()) {
            let (mut state, mut bus) = make();
            state.r[0] = a;
            state.r[1] = b;
            run_one(encode_ands(0, 1), &mut state, &mut bus);

            let expected = a & b;
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected);
            prop_assert_eq!(state.apsr.n, n);
            prop_assert_eq!(state.apsr.z, z);
        }

        #[test]
        fn eors_result_and_flags(a in any::<u32>(), b in any::<u32>()) {
            let (mut state, mut bus) = make();
            state.r[0] = a;
            state.r[1] = b;
            run_one(encode_eors(0, 1), &mut state, &mut bus);

            let expected = a ^ b;
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected);
            prop_assert_eq!(state.apsr.n, n);
            prop_assert_eq!(state.apsr.z, z);
        }

        #[test]
        fn orrs_result_and_flags(a in any::<u32>(), b in any::<u32>()) {
            let (mut state, mut bus) = make();
            state.r[0] = a;
            state.r[1] = b;
            run_one(encode_orrs(0, 1), &mut state, &mut bus);

            let expected = a | b;
            let (n, z) = ref_nz(expected);
            prop_assert_eq!(state.r[0], expected);
            prop_assert_eq!(state.apsr.n, n);
            prop_assert_eq!(state.apsr.z, z);
        }
    }
}
