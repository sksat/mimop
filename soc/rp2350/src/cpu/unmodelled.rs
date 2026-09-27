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
//! The classification is only consulted *after* the decoder produced
//! `Undefined`, so it is harmless for it to also cover encodings the decoder
//! already implements (they never reach it). It errs on the side of
//! halting: an UNPREDICTABLE / reserved sub-encoding inside a covered space
//! halts rather than faults.
//!
//! Covered spaces (ARMv8-M ARM C2.3, "DSP extension" and the unallocated
//! memory hints):
//!
//! * DSP data processing (register), `hw1 = 1111 1010 op1 Rn`,
//!   `hw2 = 1111 Rd op2 Rm`: parallel add/subtract (op1 = 1xxx,
//!   op2 = 0xxx), QADD/QDADD/QSUB/QDSUB (op1 = 1000, op2 = 10xx), SEL
//!   (op1 = 1010, op2 = 10xx), SXTAB16/SXTB16/UXTAB16/UXTB16
//!   (op1 = 001x, op2 = 1xxx).
//! * DSP multiply / multiply-accumulate, `hw1 = 1111 1011 0 op1 Rn`,
//!   op1 != 000, `hw2[7:6] = 00`: SMLA<x><y>, SMLAD, SMLAW, SMLSD, SMMLA,
//!   SMMLS, USADA8 and their non-accumulating forms.
//! * DSP long multiply, `hw1 = 1111 1011 1 op1 Rn`: SMLAL<x><y>
//!   (op1 = 100, op2 = 10xx), SMLALD (100, 110x), SMLSLD (101, 110x),
//!   UMAAL (110, 0110).
//! * SSAT16 / USAT16 (plain binary immediate, `hw1 = 11110 0 11 x010 Rn`,
//!   `hw2 = 0 000 Rd 00 xx imm4`).
//! * LDRH / LDRSH with Rt = PC: "unallocated memory hints", which execute
//!   as NOP on silicon but are deliberately left undecoded
//!   (`decode_load_store_single`).

/// `true` if the 32-bit encoding `hw1:hw2` lies in an architecturally
/// defined space the emulator does not model (see the module docs).
pub fn is_unmodelled_defined(hw1: u16, hw2: u16) -> bool {
    is_dsp(hw1, hw2) || is_halfword_load_hint(hw1, hw2)
}

fn is_dsp(hw1: u16, hw2: u16) -> bool {
    let op1 = (hw1 >> 4) & 0xF;
    match hw1 & 0xFF80 {
        // Data processing (register): hw2[15:12] must be 1111.
        0xFA00 | 0xFA80 => {
            if hw2 & 0xF000 != 0xF000 {
                return false;
            }
            let op2 = (hw2 >> 4) & 0xF;
            let parallel = op1 & 0x8 != 0 && op2 & 0x8 == 0;
            let sat_or_sel = (op1 == 0b1000 || op1 == 0b1010) && op2 & 0xC == 0x8;
            let extend16 = (op1 == 0b0010 || op1 == 0b0011) && op2 & 0x8 != 0;
            parallel || sat_or_sel || extend16
        }
        // Multiply, multiply accumulate, absolute difference.
        0xFB00 => (op1 & 0x7) != 0 && hw2 & 0x00C0 == 0,
        // Long multiply, long multiply accumulate, divide.
        0xFB80 => {
            let op2 = (hw2 >> 4) & 0xF;
            match op1 & 0x7 {
                0b100 => op2 & 0xC == 0x8 || op2 & 0xE == 0xC,
                0b101 => op2 & 0xE == 0xC,
                0b110 => op2 == 0b0110,
                _ => false,
            }
        }
        _ => is_sat16(hw1, hw2),
    }
}

fn is_sat16(hw1: u16, hw2: u16) -> bool {
    let op = hw1 & 0xFBF0;
    (op == 0xF320 || op == 0xF3A0) && hw2 & 0x8000 == 0 && hw2 & 0x70C0 == 0
}

fn is_halfword_load_hint(hw1: u16, hw2: u16) -> bool {
    // 1111 100 S U 01 1 Rn : LDRH / LDRSH (all addressing forms).
    hw1 & 0xFE70 == 0xF830 && hw2 >> 12 == 0xF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsp_encodings_are_unmodelled() {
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
            assert!(is_unmodelled_defined(hw1, hw2), "{name}");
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
    fn non_dsp_and_undefined_encodings_are_not_unmodelled() {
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
