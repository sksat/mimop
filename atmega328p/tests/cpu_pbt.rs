//! Property-based tests for AVR CPU: decoder, arithmetic/logic flags, data transfer,
//! branches, pointer LD/ST, skip instructions, and LPM.

use proptest::prelude::*;

use essiun_atmega328p::cpu::decode::{DecodedInsn, decode};
use essiun_atmega328p::cpu::execute::{ExecResult, execute};
use essiun_atmega328p::cpu::state::*;
use essiun_core::bus::MockBus;

/// Create a MockBus covering the AVR data address space (0x0000-0x08FF).
fn avr_bus() -> MockBus {
    MockBus::new(0, 0x0900)
}

/// Execute instruction with cpu state and return (cpu, result).
fn exec(cpu: &mut AvrCpuState, bus: &mut MockBus, flash: &[u8], insn: DecodedInsn) -> ExecResult {
    execute(cpu, bus, &(), flash, insn).unwrap()
}

// === Decoder properties ===

mod decoder {
    use super::*;

    proptest! {
        /// Any 16-bit word should decode without panic.
        #[test]
        fn any_u16_decodes_without_panic(w in any::<u16>()) {
            let _ = decode(w, 0);
        }

        /// Any pair of 16-bit words should decode without panic (covers 32-bit insns).
        #[test]
        fn any_u16_pair_decodes_without_panic(w1 in any::<u16>(), w2 in any::<u16>()) {
            let d = decode(w1, w2);
            prop_assert!(d.words == 1 || d.words == 2);
        }

        /// Decoded instruction word count is consistent: 1-word insns never have
        /// JMP/CALL/LDS/STS variants, 2-word insns always do.
        #[test]
        fn word_count_consistency(w1 in any::<u16>(), w2 in any::<u16>()) {
            let d = decode(w1, w2);
            match d.insn {
                DecodedInsn::Jmp { .. } | DecodedInsn::Call { .. }
                | DecodedInsn::Lds { .. } | DecodedInsn::Sts { .. } => {
                    prop_assert_eq!(d.words, 2, "32-bit insn should be 2 words");
                }
                _ => {
                    // 1-word is the common case, but Unknown could be either
                    if !matches!(d.insn, DecodedInsn::Unknown { .. }) {
                        prop_assert_eq!(d.words, 1, "non-32bit insn should be 1 word");
                    }
                }
            }
        }
    }
}

// === Arithmetic flag properties ===

mod arithmetic {
    use super::*;

    /// Execute a single instruction with given register values.
    fn exec_insn(insn: DecodedInsn, r: &[(u8, u8)]) -> (AvrCpuState, ExecResult) {
        let mut cpu = AvrCpuState::new();
        for &(reg, val) in r {
            cpu.r[reg as usize] = val;
        }
        let mut bus = avr_bus();
        let result = execute(&mut cpu, &mut bus, &(), &[], insn).unwrap();
        (cpu, result)
    }

    proptest! {
        /// ADD: result = Rd + Rr (mod 256)
        #[test]
        fn add_result(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu, res) = exec_insn(
                DecodedInsn::Add { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            let expected = rd_val.wrapping_add(rr_val);
            prop_assert_eq!(cpu.r[0], expected);
            prop_assert_eq!(res.cycles, 1);
        }

        /// ADD: Z flag iff result == 0
        #[test]
        fn add_zero_flag(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Add { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            let result = rd_val.wrapping_add(rr_val);
            prop_assert_eq!(cpu.z(), result == 0);
        }

        /// ADD: C flag iff unsigned overflow
        #[test]
        fn add_carry_flag(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Add { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            let sum = rd_val as u16 + rr_val as u16;
            prop_assert_eq!(cpu.c(), sum > 0xFF);
        }

        /// ADD: N flag = result bit 7
        #[test]
        fn add_negative_flag(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Add { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            let result = rd_val.wrapping_add(rr_val);
            prop_assert_eq!(cpu.n(), result & 0x80 != 0);
        }

        /// ADD: S = N xor V
        #[test]
        fn add_sign_flag(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Add { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            prop_assert_eq!(cpu.s(), cpu.n() ^ cpu.v());
        }

        /// SUB: result = Rd - Rr (mod 256)
        #[test]
        fn sub_result(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Sub { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            prop_assert_eq!(cpu.r[0], rd_val.wrapping_sub(rr_val));
        }

        /// SUB: C flag iff unsigned borrow
        #[test]
        fn sub_carry_flag(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Sub { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            prop_assert_eq!(cpu.c(), (rd_val as u16) < (rr_val as u16));
        }

        /// CP does not modify Rd
        #[test]
        fn cp_preserves_rd(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Cp { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            prop_assert_eq!(cpu.r[0], rd_val);
        }

        /// CP sets same flags as SUB
        #[test]
        fn cp_flags_match_sub(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let (cpu_cp, _) = exec_insn(
                DecodedInsn::Cp { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            let (cpu_sub, _) = exec_insn(
                DecodedInsn::Sub { d: 0, r: 1 },
                &[(0, rd_val), (1, rr_val)],
            );
            prop_assert_eq!(cpu_cp.sreg, cpu_sub.sreg, "CP and SUB flags should match");
        }

        /// NEG: result = 0 - Rd, C set iff result != 0
        #[test]
        fn neg_result_and_carry(rd_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Neg { d: 0 },
                &[(0, rd_val)],
            );
            prop_assert_eq!(cpu.r[0], 0u8.wrapping_sub(rd_val));
            prop_assert_eq!(cpu.c(), rd_val != 0);
        }

        /// COM: result = !Rd, C always set
        #[test]
        fn com_result_and_carry(rd_val in any::<u8>()) {
            let (cpu, _) = exec_insn(
                DecodedInsn::Com { d: 0 },
                &[(0, rd_val)],
            );
            prop_assert_eq!(cpu.r[0], !rd_val);
            prop_assert!(cpu.c());
        }

        /// INC/DEC: INC then DEC returns to original value
        #[test]
        fn inc_dec_roundtrip(val in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Inc { d: 0 }).unwrap();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Dec { d: 0 }).unwrap();
            prop_assert_eq!(cpu.r[0], val);
        }

        /// SUBI: equivalent to SUB Rd, K
        #[test]
        fn subi_matches_sub(rd_val in any::<u8>(), k in any::<u8>()) {
            let (cpu_subi, _) = exec_insn(
                DecodedInsn::Subi { d: 16, k },
                &[(16, rd_val)],
            );
            let (cpu_sub, _) = exec_insn(
                DecodedInsn::Sub { d: 0, r: 1 },
                &[(0, rd_val), (1, k)],
            );
            prop_assert_eq!(cpu_subi.r[16], cpu_sub.r[0], "SUBI result should match SUB");
            prop_assert_eq!(cpu_subi.sreg, cpu_sub.sreg, "SUBI flags should match SUB");
        }
    }
}

// === Logic / Shift properties ===

mod logic {
    use super::*;

    fn exec_one(insn: DecodedInsn, r: &[(u8, u8)]) -> AvrCpuState {
        let mut cpu = AvrCpuState::new();
        for &(reg, val) in r {
            cpu.r[reg as usize] = val;
        }
        let mut bus = avr_bus();
        execute(&mut cpu, &mut bus, &(), &[], insn).unwrap();
        cpu
    }

    proptest! {
        /// AND: result = Rd & Rr, V always cleared
        #[test]
        fn and_result(a in any::<u8>(), b in any::<u8>()) {
            let cpu = exec_one(DecodedInsn::And { d: 0, r: 1 }, &[(0, a), (1, b)]);
            prop_assert_eq!(cpu.r[0], a & b);
            prop_assert!(!cpu.v());
        }

        /// OR: result = Rd | Rr
        #[test]
        fn or_result(a in any::<u8>(), b in any::<u8>()) {
            let cpu = exec_one(DecodedInsn::Or { d: 0, r: 1 }, &[(0, a), (1, b)]);
            prop_assert_eq!(cpu.r[0], a | b);
            prop_assert!(!cpu.v());
        }

        /// EOR: result = Rd ^ Rr, self-XOR always zero
        #[test]
        fn eor_result(a in any::<u8>(), b in any::<u8>()) {
            let cpu = exec_one(DecodedInsn::Eor { d: 0, r: 1 }, &[(0, a), (1, b)]);
            prop_assert_eq!(cpu.r[0], a ^ b);
        }

        /// EOR with self clears register
        #[test]
        fn eor_self_clears(val in any::<u8>()) {
            let cpu = exec_one(DecodedInsn::Eor { d: 0, r: 0 }, &[(0, val)]);
            prop_assert_eq!(cpu.r[0], 0);
            prop_assert!(cpu.z());
        }

        /// LSR: result = Rd >> 1, C = old bit 0, N = 0
        #[test]
        fn lsr_result(val in any::<u8>()) {
            let cpu = exec_one(DecodedInsn::Lsr { d: 0 }, &[(0, val)]);
            prop_assert_eq!(cpu.r[0], val >> 1);
            prop_assert_eq!(cpu.c(), val & 1 != 0);
            prop_assert!(!cpu.n());
        }

        /// ASR: preserves sign bit
        #[test]
        fn asr_preserves_sign(val in any::<u8>()) {
            let cpu = exec_one(DecodedInsn::Asr { d: 0 }, &[(0, val)]);
            let expected = ((val as i8) >> 1) as u8;
            prop_assert_eq!(cpu.r[0], expected);
            prop_assert_eq!(cpu.c(), val & 1 != 0);
        }

        /// SWAP: applying twice returns original
        #[test]
        fn swap_involution(val in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Swap { d: 0 }).unwrap();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Swap { d: 0 }).unwrap();
            prop_assert_eq!(cpu.r[0], val);
        }

        /// MOV: Rd = Rr, Rr unchanged
        #[test]
        fn mov_copies(src in any::<u8>()) {
            let cpu = exec_one(DecodedInsn::Mov { d: 0, r: 1 }, &[(1, src)]);
            prop_assert_eq!(cpu.r[0], src);
            prop_assert_eq!(cpu.r[1], src);
        }

        /// LDI: Rd = K
        #[test]
        fn ldi_loads(k in any::<u8>()) {
            let cpu = exec_one(DecodedInsn::Ldi { d: 16, k }, &[]);
            prop_assert_eq!(cpu.r[16], k);
        }
    }
}

// === Data transfer: bus round-trip ===

mod data_transfer {
    use super::*;

    proptest! {
        /// PUSH then POP returns original value, SP unchanged
        #[test]
        fn push_pop_roundtrip(val in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let initial_sp = cpu.sp;
            let mut bus = avr_bus();

            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Push { r: 0 }).unwrap();
            cpu.r[0] = 0; // clear to prove POP restores it
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Pop { d: 0 }).unwrap();

            prop_assert_eq!(cpu.r[0], val);
            prop_assert_eq!(cpu.sp, initial_sp);
        }

        /// STS then LDS round-trips through SRAM
        #[test]
        fn sts_lds_roundtrip(val in any::<u8>(), addr in 0x0100u16..0x0900u16) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();

            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Sts { r: 0, k: addr }).unwrap();
            cpu.r[1] = 0;
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Lds { d: 1, k: addr }).unwrap();

            prop_assert_eq!(cpu.r[1], val);
        }

        /// IN then OUT round-trips through I/O registers
        #[test]
        fn out_in_roundtrip(val in any::<u8>(), io_addr in 0u8..64u8) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();

            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Out { a: io_addr, r: 0 }).unwrap();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::In { d: 1, a: io_addr }).unwrap();

            prop_assert_eq!(cpu.r[1], val, "IN should read back what OUT wrote for I/O addr 0x{:02X}", io_addr);
        }
    }
}

// === Bit manipulation properties ===

mod bit_ops {
    use super::*;

    fn exec_one(insn: DecodedInsn, r: &[(u8, u8)]) -> AvrCpuState {
        let mut cpu = AvrCpuState::new();
        for &(reg, val) in r {
            cpu.r[reg as usize] = val;
        }
        let mut bus = avr_bus();
        execute(&mut cpu, &mut bus, &(), &[], insn).unwrap();
        cpu
    }

    proptest! {
        /// BST then BLD round-trips a bit through T flag
        #[test]
        fn bst_bld_roundtrip(val in any::<u8>(), bit in 0u8..8) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();

            // BST R0, bit → T = R0[bit]
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Bst { d: 0, b: bit }).unwrap();
            let t_val = cpu.flag(SREG_T);
            prop_assert_eq!(t_val, (val >> bit) & 1 != 0);

            // BLD R1, bit → R1[bit] = T
            cpu.r[1] = 0;
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Bld { d: 1, b: bit }).unwrap();
            prop_assert_eq!((cpu.r[1] >> bit) & 1, t_val as u8);
        }

        /// BSET then BCLR: flag set then cleared
        #[test]
        fn bset_bclr_roundtrip(bit in 0u8..8) {
            let cpu_set = exec_one(DecodedInsn::Bset { s: bit }, &[]);
            prop_assert!(cpu_set.flag(bit));

            let mut cpu = cpu_set;
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Bclr { s: bit }).unwrap();
            prop_assert!(!cpu.flag(bit));
        }
    }
}

// === ADIW/SBIW 16-bit properties ===

mod wide_arith {
    use super::*;

    proptest! {
        /// ADIW: result = Rd+1:Rd + K
        #[test]
        fn adiw_result(lo in any::<u8>(), hi in any::<u8>(), k in 0u8..64) {
            let mut cpu = AvrCpuState::new();
            cpu.r[24] = lo;
            cpu.r[25] = hi;
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Adiw { d: 24, k }).unwrap();
            let original = u16::from_le_bytes([lo, hi]);
            let expected = original.wrapping_add(k as u16);
            prop_assert_eq!(cpu.reg_pair(24), expected);
        }

        /// SBIW: result = Rd+1:Rd - K
        #[test]
        fn sbiw_result(lo in any::<u8>(), hi in any::<u8>(), k in 0u8..64) {
            let mut cpu = AvrCpuState::new();
            cpu.r[24] = lo;
            cpu.r[25] = hi;
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Sbiw { d: 24, k }).unwrap();
            let original = u16::from_le_bytes([lo, hi]);
            let expected = original.wrapping_sub(k as u16);
            prop_assert_eq!(cpu.reg_pair(24), expected);
        }

        /// ADIW then SBIW round-trips
        #[test]
        fn adiw_sbiw_roundtrip(lo in any::<u8>(), hi in any::<u8>(), k in 0u8..64) {
            let mut cpu = AvrCpuState::new();
            cpu.r[24] = lo;
            cpu.r[25] = hi;
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Adiw { d: 24, k }).unwrap();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Sbiw { d: 24, k }).unwrap();
            prop_assert_eq!(cpu.r[24], lo);
            prop_assert_eq!(cpu.r[25], hi);
        }
    }
}

// === Displacement LD/ST (LDD/STD Y/Z) ===

mod displacement {
    use super::*;

    proptest! {
        /// STD Y+q then LDD Y+q round-trips through SRAM
        #[test]
        fn std_ldd_y_roundtrip(val in any::<u8>(), q in 0u8..64) {
            let mut cpu = AvrCpuState::new();
            let base: u16 = 0x0200; // SRAM region
            cpu.set_reg_pair(28, base); // Y = R29:R28
            cpu.r[0] = val;
            let mut bus = avr_bus();

            exec(&mut cpu, &mut bus, &[], DecodedInsn::StdY { r: 0, q });
            cpu.r[1] = 0;
            exec(&mut cpu, &mut bus, &[], DecodedInsn::LddY { d: 1, q });

            prop_assert_eq!(cpu.r[1], val, "LDD Y+{} should read back STD value", q);
            // Y pointer should be unchanged
            prop_assert_eq!(cpu.reg_pair(28), base);
        }

        /// STD Z+q then LDD Z+q round-trips through SRAM
        #[test]
        fn std_ldd_z_roundtrip(val in any::<u8>(), q in 0u8..64) {
            let mut cpu = AvrCpuState::new();
            let base: u16 = 0x0300;
            cpu.set_reg_pair(30, base); // Z = R31:R30
            cpu.r[0] = val;
            let mut bus = avr_bus();

            exec(&mut cpu, &mut bus, &[], DecodedInsn::StdZ { r: 0, q });
            cpu.r[1] = 0;
            exec(&mut cpu, &mut bus, &[], DecodedInsn::LddZ { d: 1, q });

            prop_assert_eq!(cpu.r[1], val, "LDD Z+{} should read back STD value", q);
            prop_assert_eq!(cpu.reg_pair(30), base);
        }
    }
}

// === Pointer LD/ST with pre-dec/post-inc ===

mod pointer_ldst {
    use super::*;

    proptest! {
        /// ST Y+ (post-increment) stores and increments Y
        #[test]
        fn st_y_inc(val in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            let base: u16 = 0x0200;
            cpu.set_reg_pair(28, base);
            cpu.r[0] = val;
            let mut bus = avr_bus();

            exec(&mut cpu, &mut bus, &[], DecodedInsn::StYInc { r: 0 });
            prop_assert_eq!(cpu.reg_pair(28), base + 1, "Y should post-increment");

            // Read back
            cpu.set_reg_pair(30, base); // Use Z to read
            exec(&mut cpu, &mut bus, &[], DecodedInsn::LddZ { d: 1, q: 0 });
            prop_assert_eq!(cpu.r[1], val);
        }

        /// LD Z+ (post-increment) loads and increments Z
        #[test]
        fn ld_z_inc(val in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            let base: u16 = 0x0200;
            cpu.set_reg_pair(30, base);
            let mut bus = avr_bus();

            // Store a value first via STS
            cpu.r[0] = val;
            exec(&mut cpu, &mut bus, &[], DecodedInsn::Sts { r: 0, k: base });

            // LD Z+
            cpu.set_reg_pair(30, base);
            exec(&mut cpu, &mut bus, &[], DecodedInsn::LdZInc { d: 1 });
            prop_assert_eq!(cpu.r[1], val);
            prop_assert_eq!(cpu.reg_pair(30), base + 1, "Z should post-increment");
        }

        /// ST -Y (pre-decrement) decrements then stores
        #[test]
        fn st_y_dec(val in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            let base: u16 = 0x0201;
            cpu.set_reg_pair(28, base);
            cpu.r[0] = val;
            let mut bus = avr_bus();

            exec(&mut cpu, &mut bus, &[], DecodedInsn::StYDec { r: 0 });
            prop_assert_eq!(cpu.reg_pair(28), base - 1, "Y should pre-decrement");

            // Read back from decremented address
            cpu.set_reg_pair(30, base - 1);
            exec(&mut cpu, &mut bus, &[], DecodedInsn::LddZ { d: 1, q: 0 });
            prop_assert_eq!(cpu.r[1], val);
        }

        /// MOVW copies register pair
        #[test]
        fn movw_copies_pair(lo in any::<u8>(), hi in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            cpu.r[2] = lo;
            cpu.r[3] = hi;
            let mut bus = avr_bus();

            exec(&mut cpu, &mut bus, &[], DecodedInsn::Movw { d: 0, r: 2 });
            prop_assert_eq!(cpu.r[0], lo);
            prop_assert_eq!(cpu.r[1], hi);
        }

        /// ROR: rotates through carry (C→bit7, bit0→C)
        #[test]
        fn ror_carry_chain(val in any::<u8>(), carry_in: bool) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            cpu.set_flag(SREG_C, carry_in);
            let mut bus = avr_bus();

            exec(&mut cpu, &mut bus, &[], DecodedInsn::Ror { d: 0 });
            let expected = (val >> 1) | if carry_in { 0x80 } else { 0 };
            prop_assert_eq!(cpu.r[0], expected);
            prop_assert_eq!(cpu.c(), val & 1 != 0, "C should be old bit 0");
        }
    }
}

// === Branch instructions ===

mod branch {
    use super::*;

    proptest! {
        /// RJMP: PC = PC + k (relative jump, PC was pre-advanced by caller)
        #[test]
        fn rjmp_offset(start_pc in 10u32..1000, k in -10i16..10) {
            let mut cpu = AvrCpuState::new();
            // Caller advances PC by 1 before execute
            cpu.pc = start_pc + 1;
            let mut bus = avr_bus();

            let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Rjmp { k });
            prop_assert_eq!(cpu.pc as i32, (start_pc + 1) as i32 + k as i32);
            prop_assert_eq!(res.cycles, 2);
        }

        /// RCALL pushes return address and jumps
        #[test]
        fn rcall_pushes_and_jumps(start_pc in 10u32..1000, k in -10i16..10) {
            let mut cpu = AvrCpuState::new();
            cpu.pc = start_pc + 1; // caller pre-advanced
            let initial_sp = cpu.sp;
            let mut bus = avr_bus();

            let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Rcall { k });
            // PC = (start_pc+1) + k
            prop_assert_eq!(cpu.pc as i32, (start_pc + 1) as i32 + k as i32);
            // SP decremented by 2 (return address pushed)
            prop_assert_eq!(cpu.sp, initial_sp - 2);
            prop_assert_eq!(res.cycles, 3);
        }

        /// BRBS: branch taken when flag set, not taken when clear
        #[test]
        fn brbs_flag_dependent(s in 0u8..8, k in -10i8..10) {
            // Flag set → branch taken
            let mut cpu = AvrCpuState::new();
            cpu.pc = 50;
            cpu.set_flag(s, true);
            let mut bus = avr_bus();
            let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Brbs { s, k });
            prop_assert_eq!(cpu.pc as i32, 50 + k as i32);
            prop_assert_eq!(res.cycles, 2, "taken branch = 2 cycles");

            // Flag clear → not taken
            let mut cpu2 = AvrCpuState::new();
            cpu2.pc = 50;
            cpu2.set_flag(s, false);
            let res2 = exec(&mut cpu2, &mut bus, &[], DecodedInsn::Brbs { s, k });
            prop_assert_eq!(cpu2.pc, 50, "PC unchanged when not taken");
            prop_assert_eq!(res2.cycles, 1, "not-taken branch = 1 cycle");
        }

        /// BRBC: branch taken when flag clear (opposite of BRBS)
        #[test]
        fn brbc_flag_dependent(s in 0u8..8, k in -10i8..10) {
            // Flag clear → taken
            let mut cpu = AvrCpuState::new();
            cpu.pc = 50;
            cpu.set_flag(s, false);
            let mut bus = avr_bus();
            let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Brbc { s, k });
            prop_assert_eq!(cpu.pc as i32, 50 + k as i32);
            prop_assert_eq!(res.cycles, 2);

            // Flag set → not taken
            let mut cpu2 = AvrCpuState::new();
            cpu2.pc = 50;
            cpu2.set_flag(s, true);
            let res2 = exec(&mut cpu2, &mut bus, &[], DecodedInsn::Brbc { s, k });
            prop_assert_eq!(cpu2.pc, 50);
            prop_assert_eq!(res2.cycles, 1);
        }
    }

    #[test]
    fn ret_pops_pc() {
        use essiun_core::bus::BusAccessor;
        let mut cpu = AvrCpuState::new();
        // Push a return address manually
        let ret_addr: u16 = 0x0042;
        let initial_sp = cpu.sp;
        let mut bus = avr_bus();

        // Simulate RCALL by pushing PC
        bus.write8(&(), cpu.sp as u32, (ret_addr >> 8) as u8)
            .unwrap();
        cpu.sp -= 1;
        bus.write8(&(), cpu.sp as u32, ret_addr as u8).unwrap();
        cpu.sp -= 1;

        let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Ret);
        assert_eq!(cpu.pc, ret_addr as u32);
        assert_eq!(cpu.sp, initial_sp);
        assert_eq!(res.cycles, 4);
    }

    #[test]
    fn ijmp_jumps_to_z() {
        let mut cpu = AvrCpuState::new();
        cpu.set_reg_pair(30, 0x0123); // Z = 0x0123
        let mut bus = avr_bus();

        let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Ijmp);
        assert_eq!(cpu.pc, 0x0123);
        assert_eq!(res.cycles, 2);
    }

    #[test]
    fn icall_pushes_and_jumps_to_z() {
        let mut cpu = AvrCpuState::new();
        cpu.pc = 0x0050; // return address (caller pre-advanced)
        cpu.set_reg_pair(30, 0x0080); // Z = target
        let initial_sp = cpu.sp;
        let mut bus = avr_bus();

        let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Icall);
        assert_eq!(cpu.pc, 0x0080);
        assert_eq!(cpu.sp, initial_sp - 2);
        assert_eq!(res.cycles, 3);
    }
}

// === Skip instructions ===

mod skip {
    use super::*;

    proptest! {
        /// SBRC: skip if bit in register is clear
        #[test]
        fn sbrc_skips_when_clear(val in any::<u8>(), b in 0u8..8) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();
            let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Sbrc { r: 0, b });
            if val & (1 << b) == 0 {
                prop_assert!(res.skip_next, "should skip when bit {} is clear in 0x{:02X}", b, val);
            } else {
                prop_assert!(!res.skip_next, "should not skip when bit {} is set in 0x{:02X}", b, val);
            }
        }

        /// SBRS: skip if bit in register is set
        #[test]
        fn sbrs_skips_when_set(val in any::<u8>(), b in 0u8..8) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();
            let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Sbrs { r: 0, b });
            if val & (1 << b) != 0 {
                prop_assert!(res.skip_next);
            } else {
                prop_assert!(!res.skip_next);
            }
        }

        /// CPSE: skip if Rd == Rr
        #[test]
        fn cpse_skips_when_equal(a in any::<u8>(), b in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = a;
            cpu.r[1] = b;
            let mut bus = avr_bus();
            let res = exec(&mut cpu, &mut bus, &[], DecodedInsn::Cpse { d: 0, r: 1 });
            prop_assert_eq!(res.skip_next, a == b);
        }
    }
}

// === LPM (Load Program Memory) ===

mod lpm {
    use super::*;

    proptest! {
        /// LPM Z: loads byte from flash[Z] into R0
        #[test]
        fn lpm_z_reads_flash(val in any::<u8>(), addr in 0u16..256) {
            let mut cpu = AvrCpuState::new();
            cpu.set_reg_pair(30, addr); // Z
            let mut bus = avr_bus();
            let mut flash = vec![0u8; 512];
            flash[addr as usize] = val;

            exec(&mut cpu, &mut bus, &flash, DecodedInsn::LpmZ { d: 0 });
            prop_assert_eq!(cpu.r[0], val, "LPM Z should load flash[0x{:04X}]", addr);
            // Z unchanged
            prop_assert_eq!(cpu.reg_pair(30), addr);
        }

        /// LPM Z+: loads byte and post-increments Z
        #[test]
        fn lpm_z_inc(val in any::<u8>(), addr in 0u16..256) {
            let mut cpu = AvrCpuState::new();
            cpu.set_reg_pair(30, addr);
            let mut bus = avr_bus();
            let mut flash = vec![0u8; 512];
            flash[addr as usize] = val;

            exec(&mut cpu, &mut bus, &flash, DecodedInsn::LpmZInc { d: 1 });
            prop_assert_eq!(cpu.r[1], val);
            prop_assert_eq!(cpu.reg_pair(30), addr + 1, "Z should post-increment");
        }
    }

    #[test]
    fn lpm_bare_reads_into_r0() {
        let mut cpu = AvrCpuState::new();
        cpu.set_reg_pair(30, 0x0005); // Z = 5
        let mut bus = avr_bus();
        let mut flash = vec![0u8; 16];
        flash[5] = 0xAB;

        exec(&mut cpu, &mut bus, &flash, DecodedInsn::Lpm);
        assert_eq!(cpu.r[0], 0xAB);
    }
}
