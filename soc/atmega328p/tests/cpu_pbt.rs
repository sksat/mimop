//! AVR CPU integration property tests.
//!
//! # Phase S-5 (a) scope reduction
//!
//! Before Phase S-5 (a) this file held a large set of single-instruction
//! property tests covering ADD/SUB/AND/OR/EOR/ASR/LSR/MOV/LDI/PUSH/POP/...
//! plus their flag behaviour. All of those single-instruction properties
//! are now expressed declaratively in `soc/atmega328p/src/isa_spec/`
//! (see `AVR_ADD`, `AVR_SUB`, `AVR_AND`, ... and driven by
//! `tests/isa_spec_runner.rs`). The duplication was removed here.
//!
//! What remains:
//!
//! - **Decoder robustness** (the `decoder` module). Verifies that the
//!   `decode()` dispatch never panics on arbitrary 16-bit words and that
//!   the reported word count is consistent. This is a structural property
//!   of the dispatch table — not an instruction-semantics property — so
//!   it doesn't fit the `InstructionSpec` IR and stays here.
//!
//! - **Multi-instruction sequence tests** (the remaining modules).
//!   PUSH/POP round-trips, STS/LDS round-trips, BST/BLD T-flag transit,
//!   INC/DEC inverse, SWAP involution, ADIW/SBIW round-trip, LD/ST with
//!   pre-dec / post-inc effects observed through a second LD, etc.
//!   These compose multiple instructions across the bus / register file
//!   and are the correct fit for the Layer 2 (sequence DSL) S-3 effort
//!   rather than Layer 1 single-instruction specs. They are kept here
//!   for now as Rust-native sequence tests; the eventual migration to
//!   the assert DSL is tracked separately.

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
//
// Structural properties of the decode dispatch table. Kept here because
// the `InstructionSpec` IR describes a single instruction's semantics;
// these tests instead verify that the decoder never panics and reports
// consistent word counts across the entire 16/32-bit input space.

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

// === Multi-instruction sequence tests ===
//
// These tests compose two or more instructions to verify properties
// that span across instructions (round-trips, post-state observed
// through a subsequent load, etc.). They are not Layer 1 single-
// instruction specs and would naturally migrate to the Layer 2 (S-3)
// assert DSL. Until that migration they stay here as Rust-native
// sequence tests.

mod arithmetic_sequences {
    use super::*;

    proptest! {
        /// INC then DEC returns to original value.
        #[test]
        fn inc_dec_roundtrip(val in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Inc { d: 0 }).unwrap();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Dec { d: 0 }).unwrap();
            prop_assert_eq!(cpu.r[0], val);
        }

        /// SUBI K is observationally identical to SUB Rd, Rr with Rr = K.
        /// Cross-instruction equivalence; not a property of either spec
        /// in isolation.
        #[test]
        fn subi_matches_sub(rd_val in any::<u8>(), k in any::<u8>()) {
            let mut cpu_subi = AvrCpuState::new();
            cpu_subi.r[16] = rd_val;
            let mut bus = avr_bus();
            execute(&mut cpu_subi, &mut bus, &(), &[], DecodedInsn::Subi { d: 16, k }).unwrap();

            let mut cpu_sub = AvrCpuState::new();
            cpu_sub.r[0] = rd_val;
            cpu_sub.r[1] = k;
            execute(&mut cpu_sub, &mut bus, &(), &[], DecodedInsn::Sub { d: 0, r: 1 }).unwrap();

            prop_assert_eq!(cpu_subi.r[16], cpu_sub.r[0], "SUBI result should match SUB");
            prop_assert_eq!(cpu_subi.sreg, cpu_sub.sreg, "SUBI flags should match SUB");
        }

        /// CP flags identical to SUB flags for the same operand pair.
        #[test]
        fn cp_flags_match_sub(rd_val in any::<u8>(), rr_val in any::<u8>()) {
            let mut cpu_cp = AvrCpuState::new();
            cpu_cp.r[0] = rd_val;
            cpu_cp.r[1] = rr_val;
            let mut bus = avr_bus();
            execute(&mut cpu_cp, &mut bus, &(), &[], DecodedInsn::Cp { d: 0, r: 1 }).unwrap();

            let mut cpu_sub = AvrCpuState::new();
            cpu_sub.r[0] = rd_val;
            cpu_sub.r[1] = rr_val;
            execute(&mut cpu_sub, &mut bus, &(), &[], DecodedInsn::Sub { d: 0, r: 1 }).unwrap();

            prop_assert_eq!(cpu_cp.sreg, cpu_sub.sreg, "CP and SUB flags should match");
        }
    }
}

mod logic_sequences {
    use super::*;

    proptest! {
        /// SWAP twice returns the original byte.
        #[test]
        fn swap_involution(val in any::<u8>()) {
            let mut cpu = AvrCpuState::new();
            cpu.r[0] = val;
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Swap { d: 0 }).unwrap();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Swap { d: 0 }).unwrap();
            prop_assert_eq!(cpu.r[0], val);
        }
    }
}

// === Data transfer: bus round-trips ===

mod data_transfer {
    use super::*;

    proptest! {
        /// PUSH then POP returns original value, SP unchanged.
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

        /// STS then LDS round-trips through SRAM.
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

        /// OUT then IN round-trips through I/O registers.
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

// === Bit manipulation sequences ===

mod bit_ops_sequences {
    use super::*;

    proptest! {
        /// BST then BLD round-trips a bit through the T flag.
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

        /// BSET then BCLR: flag set then cleared.
        #[test]
        fn bset_bclr_roundtrip(bit in 0u8..8) {
            let mut cpu = AvrCpuState::new();
            let mut bus = avr_bus();
            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Bset { s: bit }).unwrap();
            prop_assert!(cpu.flag(bit));

            execute(&mut cpu, &mut bus, &(), &[], DecodedInsn::Bclr { s: bit }).unwrap();
            prop_assert!(!cpu.flag(bit));
        }
    }
}

// === ADIW/SBIW round-trip ===

mod wide_arith_sequences {
    use super::*;

    proptest! {
        /// ADIW then SBIW round-trips the full 16-bit pair value.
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

// === Displacement LD/ST (LDD/STD Y/Z) round-trips ===

mod displacement_sequences {
    use super::*;

    proptest! {
        /// STD Y+q then LDD Y+q round-trips through SRAM, Y unchanged.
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
            prop_assert_eq!(cpu.reg_pair(28), base);
        }

        /// STD Z+q then LDD Z+q round-trips through SRAM, Z unchanged.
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

// === Pointer LD/ST with pre-dec/post-inc, observed via a second access ===

mod pointer_ldst_sequences {
    use super::*;

    proptest! {
        /// ST Y+ (post-increment) stores then increments Y; verify both the
        /// memory contents (read back through Z) and the post-state Y.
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

        /// LD Z+ (post-increment) loads from MEM[Z] and increments Z.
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

        /// ST -Y (pre-decrement) decrements Y first, then stores at the
        /// new address; verify the byte is at base-1, not base.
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
    }
}

// === Branch flow: paired RCALL/RET, IJMP/ICALL ===

mod branch_sequences {
    use super::*;

    /// RET restores PC from a manually-pushed return address.
    #[test]
    fn ret_pops_pc() {
        use essiun_core::bus::BusAccessor;
        let mut cpu = AvrCpuState::new();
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

// === LPM (Load Program Memory) ===

mod lpm_sequences {
    use super::*;

    /// `LPM` (bare, no operand) reads flash[Z] into R0. Covered here as
    /// a focused regression test for the implicit-R0 destination.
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
