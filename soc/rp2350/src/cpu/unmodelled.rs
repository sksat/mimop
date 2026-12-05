//! Architecturally *defined* Thumb-32 encodings the emulator does not model
//! yet.
//!
//! The decoder returns [`DecodedInsn::Undefined`](super::decode::DecodedInsn)
//! both for encodings that are UNDEFINED on the Cortex-M33 and for encodings
//! that real RP2350 silicon executes but the emulator has not implemented.
//! Since fault step F1 the former are delivered as an UNDEFINSTR UsageFault;
//! delivering the latter the same way would make an emulator gap look like a
//! firmware bug (the firmware's HardFault handler, typically `b .` or
//! `bkpt`, would swallow it). [`is_unmodelled_defined`] recognises those
//! encoding spaces so the executor can stop with
//! [`CpuError::UnmodelledInstruction`](super::execute::CpuError) (an
//! emulator halt, never delivered) instead.
//!
//! The DSP extension used to be listed here; it is now decoded
//! (`cpu::dsp`), so a DSP-space word that still decodes as `Undefined` is an
//! UNPREDICTABLE register choice or a should-be-zero violation and is
//! delivered as UNDEFINSTR like any other refused encoding.
//!
//! The classification is only consulted *after* the decoder produced
//! `Undefined`, so it is harmless for it to also cover encodings the decoder
//! already implements (they never reach it). It errs on the side of
//! halting: an UNPREDICTABLE / reserved sub-encoding inside a covered space
//! halts rather than faults.
//!
//! Covered spaces:
//!
//! * LDRH / LDRSH with Rt = PC: "unallocated memory hints" (ARMv8-M ARM
//!   C2.3), which execute as NOP on silicon but are deliberately left
//!   undecoded (`decode_load_store_single`).
//! * VLSTM / VLLDM (`1110 1100 001L Rn | 0000 1010 0000 0000`): Secure lazy
//!   FP state save/restore. The decoder returns `Undefined` because the
//!   pseudocode is `if !IsSecure() then UNDEFINED` and this model has no
//!   Security Extension, but RP2350 silicon runs Secure and executes them
//!   (e.g. libgcc's CMSE `__gnu_cmse_nonsecure_call`). Delivering
//!   UNDEFINSTR would make that emulator gap look like a firmware bug, so
//!   they stop the emulator instead.

use super::MainlineArch;
use super::profile::MainlineProfile;

/// `true` if the 32-bit encoding `hw1:hw2` lies in an architecturally
/// defined space the emulator does not model (see the module docs).
pub fn is_unmodelled_defined(hw1: u16, hw2: u16) -> bool {
    is_halfword_load_hint(hw1, hw2) || is_vlstm_vlldm(hw1, hw2)
}

/// [`is_unmodelled_defined`] restricted to the encodings `P` defines.
/// VLSTM / VLLDM are ARMv8-M only, so on ARMv7-M they are plainly
/// UNDEFINED (the CP10 P:U:W = 001 row, DDI 0403E A6.4) and must be
/// delivered as UNDEFINSTR, not halt as an emulator gap. Profile-rejected
/// encodings never reach this: none of them lies in a covered space.
pub fn is_unmodelled_defined_for<P: MainlineProfile>(hw1: u16, hw2: u16) -> bool {
    if P::ARCH == MainlineArch::V7EM {
        is_halfword_load_hint(hw1, hw2)
    } else {
        is_unmodelled_defined(hw1, hw2)
    }
}

fn is_vlstm_vlldm(hw1: u16, hw2: u16) -> bool {
    hw1 & 0xFFE0 == 0xEC20 && hw2 == 0x0A00
}

fn is_halfword_load_hint(hw1: u16, hw2: u16) -> bool {
    // 1111 100 S U 01 1 Rn : LDRH / LDRSH (all addressing forms).
    hw1 & 0xFE70 == 0xF830 && hw2 >> 12 == 0xF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vlstm_and_vlldm_are_unmodelled() {
        for (hw1, name) in [
            (0xEC20, "vlstm r0"),
            (0xEC2D, "vlstm sp"),
            (0xEC31, "vlldm r1"),
            (0xEC3D, "vlldm sp"),
        ] {
            assert!(is_unmodelled_defined(hw1, 0x0A00), "{name}");
        }
        // Not VLSTM/VLLDM: other P/U/W rows, CP11, nonzero low bits.
        assert!(!is_unmodelled_defined(0xEC90, 0x0A04));
        assert!(!is_unmodelled_defined(0xEC20, 0x0B00));
        assert!(!is_unmodelled_defined(0xEC20, 0x0A01));
    }

    #[test]
    fn dsp_encodings_are_not_unmodelled() {
        // Decoded by `cpu::dsp`; only refused (UNPREDICTABLE) DSP words reach
        // the classifier, and those must be UNDEFINSTR, not an emulator halt.
        for (hw1, hw2, name) in [
            (0xFA90, 0xF000, "sadd16 r0, r0, r0"),
            (0xFAC1, 0xF052, "uqsub8 r0, r1, r2"),
            (0xFA82, 0xF081, "qadd r0, r1, r2"),
            (0xFAA1, 0xF082, "sel r0, r1, r2"),
            (0xFA2F, 0xF081, "sxtb16 r0, r1"),
            (0xFA31, 0xF082, "uxtab16 r0, r1, r2"),
            (0xFB11, 0xF002, "smulbb r0, r1, r2"),
            (0xFB21, 0x3002, "smlad r0, r1, r2, r3"),
            (0xFB51, 0xF002, "smmul r0, r1, r2"),
            (0xFB71, 0xF002, "usad8 r0, r1, r2"),
            (0xFBC2, 0x0183, "smlalbb r0, r1, r2, r3"),
            (0xFBC2, 0x01C3, "smlald r0, r1, r2, r3"),
            (0xFBD2, 0x01C3, "smlsld r0, r1, r2, r3"),
            (0xFBE2, 0x0163, "umaal r0, r1, r2, r3"),
            (0xF321, 0x0007, "ssat16 r0, #8, r1"),
            (0xF3A1, 0x0007, "usat16 r0, #7, r1"),
        ] {
            assert!(!is_unmodelled_defined(hw1, hw2), "{name}");
        }
    }

    #[test]
    fn halfword_loads_to_pc_are_unmodelled_hints() {
        assert!(is_unmodelled_defined(0xF8B0, 0xF000), "ldrh.w pc, [r0]");
        assert!(is_unmodelled_defined(0xF9B0, 0xF000), "ldrsh.w pc, [r0]");
        assert!(is_unmodelled_defined(0xF830, 0xF000), "ldrh.w pc, [r0, r0]");
        assert!(
            !is_unmodelled_defined(0xF8B0, 0x1000),
            "ldrh.w r1 is not a hint"
        );
        assert!(
            !is_unmodelled_defined(0xF8A0, 0xF000),
            "strh pc is not a hint"
        );
    }

    #[test]
    fn other_and_undefined_encodings_are_not_unmodelled() {
        for (hw1, hw2, name) in [
            (0xF7F0, 0xA000, "udf.w #0"),
            (0xFB01, 0xF002, "mul.w r0, r1, r2"),
            (0xFB01, 0x3012, "mls r0, r1, r2, r3"),
            (0xFB82, 0x0103, "smull r0, r1, r2, r3"),
            (0xFBB1, 0xF0F2, "udiv r0, r1, r2"),
            (0xFAB1, 0xF081, "clz r0, r1"),
            (0xFA91, 0xF0A1, "rbit r0, r1"),
            (0xFA0F, 0xF081, "sxth r0, r1"),
            (0xFA01, 0xF002, "lsl.w r0, r1, r2"),
            (0xF301, 0x0007, "ssat r0, #8, r1"),
            (0xEE30, 0x0A00, "vadd.f32 s0, s0, s0"),
        ] {
            assert!(!is_unmodelled_defined(hw1, hw2), "{name}");
        }
    }
}
