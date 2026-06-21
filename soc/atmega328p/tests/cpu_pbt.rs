//! AVR CPU integration property tests.
//!
//! # Scope (post Phase S-5 (a) + S-5 (b))
//!
//! Two earlier reductions have shrunk this file to its current minimal
//! form:
//!
//! - **Phase S-5 (a)** retired all single-instruction property tests
//!   (ADD/SUB/AND/OR/EOR/ASR/LSR/MOV/LDI/PUSH/POP/…). Their semantics
//!   are now expressed declaratively in `soc/atmega328p/src/isa_spec/`
//!   (84 `AVR_*` specs covering all 83 `DecodedInsn` variants) and
//!   driven by `tests/isa_spec_runner.rs`.
//! - **Phase S-5 (b)** retired the multi-instruction sequence tests
//!   (PUSH/POP round-trip, STS/LDS round-trip, BST↔BLD T-flag transit,
//!   ADIW/SBIW round-trip, pointer post-inc/pre-dec observation,
//!   RET/IJMP/ICALL flow, LPM bare R0, SUBI≡SUB cross-spec equivalence,
//!   etc.). They are now expressed as deterministic AVR firmware ELFs
//!   driven by the Layer 2 assertion DSL — see
//!   `tests/firmware_signature.rs` and the fixtures under
//!   `tests/fixtures/firmware_signature/`. The proptest random axis is
//!   subsumed by Layer 1 spec coverage; the deterministic fixtures pin
//!   the composition patterns that span multiple instructions.
//!
//! What remains here:
//!
//! - **Decoder robustness** (the `decoder` module). Verifies that the
//!   `decode()` dispatch never panics on arbitrary 16-bit words and
//!   that the reported word count is consistent. This is a structural
//!   property of the dispatch table — not an instruction-semantics
//!   property — so it doesn't fit the `InstructionSpec` IR and is the
//!   one thing that genuinely needs a randomized Rust test.

use proptest::prelude::*;

use essiun_atmega328p::cpu::decode::{DecodedInsn, decode};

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
