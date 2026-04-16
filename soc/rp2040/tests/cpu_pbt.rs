//! Property-based tests for RP2040 CPU subsystem.
//!
//! Covers areas NOT handled by Phase S Layer 1 (`isa_spec_runner.rs`):
//!
//! - **Decoder robustness**: any `u16` / 32-bit prefix must decode without panic
//! - **HW divider (SIO)**: quotient/remainder identity, div-by-zero, CSR ready
//!
//! ALU/shift instruction semantics are fully covered by Phase S specs in
//! `soc/rp2040/src/isa_spec/` and exercised via `isa_spec_runner.rs`. The
//! earlier `cpu_alu` module (14 ALU/shift proptests) was removed once typed
//! `PropertyCheck` variants reached parity with broader coverage (random
//! register selection, aliasing cases, polarity sweeps for `_unchanged`
//! flags, shift-by-zero / shift-by-32 edge cases).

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
