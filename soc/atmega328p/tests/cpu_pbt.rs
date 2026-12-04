//! AVR CPU integration property tests.
//!
//! Decoder dispatch properties stay here because `InstructionSpec` describes
//! instruction semantics, not whether arbitrary words decode safely. The
//! randomized tests cover panic freedom and word counts for 16-bit inputs.

use proptest::prelude::*;

use essiun_atmega328p::cpu::decode::{DecodedInsn, decode};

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
