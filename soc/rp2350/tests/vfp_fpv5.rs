//! FPv5-SP-D16 completeness: decode + execution of the FP instructions the
//! libc/libgcc decode audit found missing (VLDR/VSTR.64, VLDM/VSTM/VPUSH/
//! VPOP/FLDMX/FSTMX, 64-bit and scalar VMOV, fixed-point VCVT, VCVTR,
//! VCVTB/VCVTT, VRINT*, VCVT{A,N,P,M}, VSEL, VMAXNM/VMINNM).
//!
//! Every instruction word below was produced by
//! `arm-none-eabi-as -mcpu=cortex-m33 -mfpu=fpv5-sp-d16 -mthumb` from the
//! mnemonic in its comment, except the explicitly marked "hand-edited"
//! negative vectors (one field of an assembled word flipped). Execution runs
//! on the full `Rp2350System` (real `SystemBus`, CPACR gate) with operands
//! seeded straight into the register file, and checks results bit-exactly
//! (NaN payloads, -0.0).

use essiun_rp2350::cpu::CpuState;
use essiun_rp2350::cpu::decode::{DecodedInsn, FpRounding, InsnKind, decode};
use essiun_rp2350::system::{CpuCore, FaultPolicy, Rp2350System};

const CODE_BASE: u32 = 0x2000_0000;
const STACK_TOP: u32 = 0x2008_0000;
const DATA: u32 = 0x2000_4000;
const CPACR_FULL: u32 = 0x00F0_0000;

const QNAN_A: u32 = 0x7FC0_1234;
const QNAN_B: u32 = 0xFFC0_5678;
const SNAN: u32 = 0x7F80_0001;
const NEG_ZERO: u32 = 0x8000_0000;

fn d(hw1: u16, hw2: u16) -> DecodedInsn {
    decode(hw1, Some(hw2)).unwrap()
}

#[track_caller]
fn undef(hw1: u16, hw2: u16) {
    assert_eq!(
        d(hw1, hw2),
        DecodedInsn::Undefined { halfword: hw1 },
        "{hw1:04X} {hw2:04X} must be Undefined"
    );
}

fn f(v: f32) -> u32 {
    v.to_bits()
}

// ---------------------------------------------------------------------------
// Decode: assembler vectors
// ---------------------------------------------------------------------------

#[test]
fn decode_vldr_vstr_64() {
    use DecodedInsn::*;
    // vldr d0, [r1]
    assert_eq!(
        d(0xED91, 0x0B00),
        Vldr64 {
            dd: 0,
            rn: 1,
            imm: 0
        }
    );
    // vldr d15, [r2, #-1020]
    let want = Vldr64 {
        dd: 15,
        rn: 2,
        imm: -1020,
    };
    assert_eq!(d(0xED12, 0xFBFF), want);
    // vldr d3, [r1, #8]
    assert_eq!(
        d(0xED91, 0x3B02),
        Vldr64 {
            dd: 3,
            rn: 1,
            imm: 8
        }
    );
    // vstr d7, [sp, #16]
    let want = Vstr64 {
        dd: 7,
        rn: 13,
        imm: 16,
    };
    assert_eq!(d(0xED8D, 0x7B04), want);
    // vldr d1, [pc, #8]
    let want = Vldr64 {
        dd: 1,
        rn: 15,
        imm: 8,
    };
    assert_eq!(d(0xED9F, 0x1B02), want);
    assert_eq!(d(0xED91, 0x0B00).kind(), InsnKind::Vldr64);
    assert_eq!(d(0xED8D, 0x7B04).kind(), InsnKind::Vstr64);
    // Hand-edited: D = 1 ("vldr d16, [r1]") names a register FPv5-SP-D16
    // does not have.
    undef(0xEDD1, 0x0B00);
}

#[test]
fn decode_vldm_vstm_vpush_vpop() {
    use DecodedInsn::*;
    /// (rn, sd, count, add, wback, fx)
    type Fields = (u8, u8, u8, bool, bool, bool);
    let m = |rn, sd, count, add, wback, fx| -> Fields { (rn, sd, count, add, wback, fx) };
    let cases: &[(u16, u16, bool, Fields)] = &[
        // vldmia r0, {s0-s3}
        (0xEC90, 0x0A04, true, m(0, 0, 4, true, false, false)),
        // vldmia r0!, {s31}
        (0xECF0, 0xFA01, true, m(0, 31, 1, true, true, false)),
        // vldmdb r0!, {s4-s5}
        (0xED30, 0x2A02, true, m(0, 4, 2, false, true, false)),
        // vstmia r0, {s1-s2}
        (0xECC0, 0x0A02, false, m(0, 1, 2, true, false, false)),
        // vstmia r0!, {d0-d15}
        (0xECA0, 0x0B20, false, m(0, 0, 32, true, true, false)),
        // vstmdb r0!, {d8-d9}
        (0xED20, 0x8B04, false, m(0, 16, 4, false, true, false)),
        // vldmia r1, {d1-d2}
        (0xEC91, 0x1B04, true, m(1, 2, 4, true, false, false)),
        // vldmdb r1!, {d1-d2}
        (0xED31, 0x1B04, true, m(1, 2, 4, false, true, false)),
        // vpush {s16-s31}
        (0xED2D, 0x8A10, false, m(13, 16, 16, false, true, false)),
        // vpush {d8-d15}
        (0xED2D, 0x8B10, false, m(13, 16, 16, false, true, false)),
        // vpop {d8}
        (0xECBD, 0x8B02, true, m(13, 16, 2, true, true, false)),
        // vpop {s0}
        (0xECBD, 0x0A01, true, m(13, 0, 1, true, true, false)),
        // fldmiax r0, {d0-d15}
        (0xEC90, 0x0B21, true, m(0, 0, 32, true, false, true)),
        // fstmiax r0!, {d2-d3}
        (0xECA0, 0x2B05, false, m(0, 4, 4, true, true, true)),
        // fldmdbx r0!, {d2}
        (0xED30, 0x2B03, true, m(0, 4, 2, false, true, true)),
        // fstmdbx r0!, {d2}
        (0xED20, 0x2B03, false, m(0, 4, 2, false, true, true)),
    ];
    for &(hw1, hw2, load, (rn, sd, count, add, wback, fx)) in cases {
        let want = if load {
            Vldm {
                rn,
                sd,
                count,
                add,
                wback,
                fx,
            }
        } else {
            Vstm {
                rn,
                sd,
                count,
                add,
                wback,
                fx,
            }
        };
        assert_eq!(d(hw1, hw2), want, "{hw1:04X} {hw2:04X}");
        let kind = if load { InsnKind::Vldm } else { InsnKind::Vstm };
        assert_eq!(d(hw1, hw2).kind(), kind);
    }
}

#[test]
fn decode_vldm_vstm_unpredictable_and_reserved_forms_are_undefined() {
    // Hand-edited from the vectors above.
    undef(0xEC90, 0x0A00); // vldmia r0, {} (imm8 = 0)
    undef(0xEC9F, 0x0A04); // Rn = PC
    undef(0xECF0, 0xFA02); // {s31-s32}: past S31
    undef(0xEC90, 0x0B22); // 17 D registers
    undef(0xEC90, 0x1B20); // {d1-d16}: past D15
    undef(0xECD0, 0x0B02); // D = 1 → d16
    undef(0xEC90, 0x0B01); // fldmiax with imm8 = 1 → zero registers
    // P = U = W = 1 is UNDEFINED.
    undef(0xEDB0, 0x0A04);
    // P = U = W = 0, D = 0: reserved.
    undef(0xEC10, 0x0A04);
    undef(0xEC00, 0x0B04);
}

#[test]
fn decode_vmov_two_core_registers() {
    use DecodedInsn::*;
    // vmov r0, r1, d0
    let want = Vmov2 {
        to_arm: true,
        rt: 0,
        rt2: 1,
        sm: 0,
    };
    assert_eq!(d(0xEC51, 0x0B10), want);
    // vmov d15, r2, r3
    let want = Vmov2 {
        to_arm: false,
        rt: 2,
        rt2: 3,
        sm: 30,
    };
    assert_eq!(d(0xEC43, 0x2B1F), want);
    // vmov r4, r5, s0, s1
    let want = Vmov2 {
        to_arm: true,
        rt: 4,
        rt2: 5,
        sm: 0,
    };
    assert_eq!(d(0xEC55, 0x4A10), want);
    // vmov s30, s31, r6, r7
    let want = Vmov2 {
        to_arm: false,
        rt: 6,
        rt2: 7,
        sm: 30,
    };
    assert_eq!(d(0xEC47, 0x6A1F), want);
    assert_eq!(d(0xEC51, 0x0B10).kind(), InsnKind::Vmov2);
    // Hand-edited negatives.
    undef(0xEC47, 0x6A3F); // vmov s31, s32, r6, r7 (M = 1, Vm = 15 → S31)
    undef(0xEC43, 0x2B3F); // vmov d31, r2, r3 (M = 1)
    undef(0xEC51, 0x1B10); // vmov r1, r1, d0 (Rt == Rt2 on a read)
    undef(0xEC5F, 0x0B10); // Rt2 = PC
    undef(0xEC51, 0xFB10); // Rt = PC
    // Rt / Rt2 = SP is UNPREDICTABLE in T32 (ARMv8-M ARM VMOV two core
    // registers: `t == 13 || t2 == 13`), both directions, CP10 and CP11.
    undef(0xEC5D, 0x0B10); // vmov r0, sp, d0
    undef(0xEC51, 0xDB10); // vmov sp, r1, d0
    undef(0xEC43, 0xDB1F); // vmov d15, sp, r3
    undef(0xEC4D, 0x2B1F); // vmov d15, r2, sp
    undef(0xEC5D, 0x4A10); // vmov r4, sp, s0, s1
    undef(0xEC47, 0xDA1F); // vmov s30, s31, sp, r7
    undef(0xEC4D, 0xDA1F); // vmov s30, s31, sp, sp
    undef(0xEC51, 0x0B50); // op bits hw2[7:6] != 00
    undef(0xEC51, 0x0B00); // hw2[4] = 0
}

#[test]
fn decode_vmov_scalar_maps_to_single_register_transfer() {
    use DecodedInsn::VmovSingleReg;
    // vmov.32 d0[0], r1 → S0
    let want = VmovSingleReg {
        to_arm: false,
        sn: 0,
        rt: 1,
    };
    assert_eq!(d(0xEE00, 0x1B10), want);
    // vmov.32 d15[1], r2 → S31
    let want = VmovSingleReg {
        to_arm: false,
        sn: 31,
        rt: 2,
    };
    assert_eq!(d(0xEE2F, 0x2B10), want);
    // vmov.32 r3, d0[1] → S1
    let want = VmovSingleReg {
        to_arm: true,
        sn: 1,
        rt: 3,
    };
    assert_eq!(d(0xEE30, 0x3B10), want);
    // vmov.32 r4, d15[0] → S30
    let want = VmovSingleReg {
        to_arm: true,
        sn: 30,
        rt: 4,
    };
    assert_eq!(d(0xEE1F, 0x4B10), want);
    // Hand-edited: D = 1 (d16[0]), 8/16-bit scalar sizes (no Advanced
    // SIMD / MVE on this profile).
    undef(0xEE00, 0x1B90);
    undef(0xEE40, 0x1B10); // vmov.8 d0[0], r1
    undef(0xEE00, 0x1B30); // vmov.16 d0[0], r1
    undef(0xEE90, 0x3B10); // vmov.u8 r3, d0[0]
    // Hand-edited: hw2[3:0] is the SBZ `(0)(0)(0)(0)` field → malformed
    // (UNPREDICTABLE), rejected as Undefined.
    undef(0xEE00, 0x1B11);
    undef(0xEE30, 0x3B18);
    undef(0xEE2F, 0x2B1F);
}

#[test]
fn decode_vmrs_vmsr_other_system_registers_are_undefined() {
    undef(0xEEF8, 0x0A10); // vmrs r0, fpexc
    undef(0xEEF7, 0x0A10); // vmrs r0, mvfr0
    undef(0xEEF0, 0x3A10); // vmrs r3, fpsid
    undef(0xEEE8, 0x0A10); // vmsr fpexc, r0
}

#[test]
fn decode_vlstm_vlldm_are_undefined_without_the_security_extension() {
    // vlstm r0 / vlldm r1 / vlstm sp: ARMv8-M `if !IsSecure() then
    // UNDEFINED`, and IsSecure() is FALSE without the Security Extension.
    // The SBZ bits and CP11 / D = 1 shapes of the row are UNDEFINED too.
    for (hw1, hw2) in [
        (0xEC20, 0x0A00),
        (0xEC31, 0x0A00),
        (0xEC2D, 0x0A00),
        (0xEC3D, 0x0A00),
        (0xEC20, 0x0A01),
        (0xEC20, 0x0B00),
        (0xEC60, 0x0A00),
    ] {
        undef(hw1, hw2);
    }
}

#[test]
fn decode_vcvt_fixed_point() {
    use DecodedInsn::VcvtFixed;
    let fx = |sd, to_fixed, unsigned, size, fbits| VcvtFixed {
        sd,
        to_fixed,
        unsigned,
        size,
        fbits,
    };
    let cases = [
        (0xEEBA, 0x0AC8, fx(0, false, false, 32, 16)), // vcvt.f32.s32 s0, s0, #16
        (0xEEFB, 0x0AEF, fx(1, false, true, 32, 1)),   // vcvt.f32.u32 s1, s1, #1
        (0xEEBA, 0x1A40, fx(2, false, false, 16, 16)), // vcvt.f32.s16 s2, s2, #16
        (0xEEFB, 0x1A67, fx(3, false, true, 16, 1)),   // vcvt.f32.u16 s3, s3, #1
        (0xEEBE, 0x2AC0, fx(4, true, false, 32, 32)),  // vcvt.s32.f32 s4, s4, #32
        (0xEEFF, 0x2ACC, fx(5, true, true, 32, 8)),    // vcvt.u32.f32 s5, s5, #8
        (0xEEBE, 0x3A46, fx(6, true, false, 16, 4)),   // vcvt.s16.f32 s6, s6, #4
        (0xEEFF, 0xFA40, fx(31, true, true, 16, 16)),  // vcvt.u16.f32 s31, s31, #16
        // From the libc audit: vcvt.f32.s32 s15, s14, ... (eef8 7ae7 is the
        // *integer* form and must stay VcvtIntToF32; eeba 0ae0 = #31).
        (0xEEBA, 0x0AE0, fx(0, false, false, 32, 31)),
    ];
    for (hw1, hw2, want) in cases {
        assert_eq!(d(hw1, hw2), want, "{hw1:04X} {hw2:04X}");
        assert_eq!(d(hw1, hw2).kind(), InsnKind::VcvtFixed);
    }
    assert_eq!(d(0xEEF8, 0x7AE7).kind(), InsnKind::VcvtIntToF32);
    // Hand-edited: 16-bit form with imm4:i = 17 → frac_bits < 0.
    undef(0xEEBA, 0x1A68);
    // Double-precision (sf = 1, CP11) fixed-point conversion.
    undef(0xEEBA, 0x0BC8);
}

#[test]
fn decode_vcvtr_vcvtb_vcvtt_vrint_t0() {
    use DecodedInsn::*;
    use FpRounding::*;
    assert_eq!(
        d(0xEEBD, 0x0A60), // vcvtr.s32.f32 s0, s1
        VcvtF32ToIntRm {
            sd: 0,
            sm: 1,
            signed: true,
            rmode: Fpscr
        }
    );
    assert_eq!(
        d(0xEEFC, 0xFA40), // vcvtr.u32.f32 s31, s0
        VcvtF32ToIntRm {
            sd: 31,
            sm: 0,
            signed: false,
            rmode: Fpscr
        }
    );
    let h = |sd, sm, to_half, top| VcvtHalf {
        sd,
        sm,
        to_half,
        top,
    };
    assert_eq!(d(0xEEB2, 0x0A60), h(0, 1, false, false)); // vcvtb.f32.f16 s0, s1
    assert_eq!(d(0xEEB2, 0x1AE1), h(2, 3, false, true)); // vcvtt.f32.f16 s2, s3
    assert_eq!(d(0xEEB3, 0x2A62), h(4, 5, true, false)); // vcvtb.f16.f32 s4, s5
    assert_eq!(d(0xEEF3, 0xFACF), h(31, 30, true, true)); // vcvtt.f16.f32 s31, s30
    let r = |sd, sm, rmode, exact| VrintF32 {
        sd,
        sm,
        rmode,
        exact,
    };
    assert_eq!(d(0xEEB6, 0x0A60), r(0, 1, Fpscr, false)); // vrintr.f32 s0, s1
    assert_eq!(d(0xEEB6, 0x1AE1), r(2, 3, Zero, false)); // vrintz.f32 s2, s3
    assert_eq!(d(0xEEB7, 0x2A62), r(4, 5, Fpscr, true)); // vrintx.f32 s4, s5
    // CP11 twins are double precision → UNDEFINED on FPv5-SP.
    undef(0xEEBD, 0x0B60);
    undef(0xEEB2, 0x0B60);
    undef(0xEEB6, 0x0B60);
    // opc2 = 0111 op = 1 is VCVT between F32 and F64 → UNDEFINED.
    undef(0xEEB7, 0x0AC0);
    // opc2 = 1001 (VJCVT, not in v8-M).
    undef(0xEEB9, 0x0AC0);
    // opc = 100, op6 = 1 in the three-register group.
    undef(0xEE80, 0x0AC1);
}

#[test]
fn decode_fpv5_t1_data_processing() {
    use DecodedInsn::*;
    use FpRounding::*;
    let r = |sd, sm, rmode| VrintF32 {
        sd,
        sm,
        rmode,
        exact: false,
    };
    assert_eq!(d(0xFEB8, 0x0A60), r(0, 1, TiesAway)); // vrinta.f32 s0, s1
    assert_eq!(d(0xFEF9, 0xFA4F), r(31, 30, TiesEven)); // vrintn.f32 s31, s30
    assert_eq!(d(0xFEBA, 0x1A61), r(2, 3, PlusInf)); // vrintp.f32 s2, s3
    assert_eq!(d(0xFEBB, 0x2A62), r(4, 5, MinusInf)); // vrintm.f32 s4, s5
    let c = |sd, sm, signed, rmode| VcvtF32ToIntRm {
        sd,
        sm,
        signed,
        rmode,
    };
    assert_eq!(d(0xFEBC, 0x0AE0), c(0, 1, true, TiesAway)); // vcvta.s32.f32 s0, s1
    assert_eq!(d(0xFEBD, 0x1A61), c(2, 3, false, TiesEven)); // vcvtn.u32.f32 s2, s3
    assert_eq!(d(0xFEBE, 0x2AEF), c(4, 31, true, PlusInf)); // vcvtp.s32.f32 s4, s31
    assert_eq!(d(0xFEFF, 0xFA62), c(31, 5, false, MinusInf)); // vcvtm.u32.f32 s31, s5
    let s = |sd, sn, sm, cond| VselF32 { sd, sn, sm, cond };
    assert_eq!(d(0xFE00, 0x0A81), s(0, 1, 2, 0b0000)); // vseleq.f32 s0, s1, s2
    assert_eq!(d(0xFE52, 0x1A22), s(3, 4, 5, 0b0110)); // vselvs.f32 s3, s4, s5
    assert_eq!(d(0xFE6F, 0xFA2E), s(31, 30, 29, 0b1010)); // vselge.f32 s31, s30, s29
    assert_eq!(d(0xFE33, 0x3A84), s(6, 7, 8, 0b1100)); // vselgt.f32 s6, s7, s8
    let want = VmaxnmF32 {
        sd: 0,
        sn: 1,
        sm: 2,
    };
    assert_eq!(d(0xFE80, 0x0A81), want); // vmaxnm.f32 s0, s1, s2
    let want = VminnmF32 {
        sd: 31,
        sn: 30,
        sm: 29,
    };
    assert_eq!(d(0xFECF, 0xFA6E), want); // vminnm.f32 s31, s30, s29
    // Audit words from libc/libm.
    assert_eq!(d(0xFE07, 0x0A80).kind(), InsnKind::VselF32);
    assert_eq!(d(0xFE67, 0x7A87).kind(), InsnKind::VselF32);

    // Double precision (CP11) twins → UNDEFINED.
    undef(0xFE00, 0x0B81);
    undef(0xFE80, 0x0B81);
    undef(0xFEB8, 0x0B60);
    undef(0xFEBC, 0x0BE0);
    // Hand-edited reserved shapes.
    undef(0xFE00, 0x0AC1); // VSEL with hw2[6] = 1
    undef(0xFE90, 0x0A81); // hw1[5:4] = 01
    undef(0xFEA0, 0x0A81); // hw1[5:4] = 10
    undef(0xFEB8, 0x0AE0); // VRINTA with op (hw2[7]) = 1
    undef(0xFEB8, 0x0A20); // VRINT/VCVT group with hw2[6] = 0
    undef(0xFEB4, 0x0A60); // opc2 = 01xx in the T = 1 group
}

#[test]
fn cp10_cp11_t0_space_has_no_silent_stub_left() {
    // Across the whole T = 0 CP10/CP11 space (every hw1 prefix, all low
    // bytes of hw2 and a few Rt/Vd nibbles), no word is on the silent
    // `CoprocStub` (VLSTM / VLLDM, the last ones, are UNDEFINED now).
    for hw1 in (0xEC00u16..=0xEFFF).filter(|hw1| hw1 & 0xEC00 == 0xEC00) {
        for cp in [0x0A00u16, 0x0B00] {
            for hi in [0x0000u16, 0x7000, 0xF000] {
                for lo in 0u16..=0xFF {
                    let hw2 = hi | cp | lo;
                    assert_ne!(
                        d(hw1, hw2).kind(),
                        InsnKind::CoprocStub,
                        "{hw1:04X} {hw2:04X} is still a silent stub"
                    );
                }
            }
        }
    }
}

#[test]
fn cp10_cp11_t1_space_decodes_or_is_undefined() {
    for hw1 in (0xFC00u16..=0xFFFF).filter(|hw1| hw1 & 0xEC00 == 0xEC00) {
        for cp in [0x0A00u16, 0x0B00] {
            for hi in [0x0000u16, 0x7000, 0xF000] {
                for lo in 0u16..=0xFF {
                    let hw2 = hi | cp | lo;
                    let kind = d(hw1, hw2).kind();
                    assert_ne!(kind, InsnKind::CoprocStub, "{hw1:04X} {hw2:04X}");
                    let dp_shape = hw1 & 0x0F00 == 0x0E00 && hw2 & 0x0010 == 0;
                    if !dp_shape || cp == 0x0B00 {
                        assert_eq!(kind, InsnKind::Undefined, "{hw1:04X} {hw2:04X}");
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Execution harness
// ---------------------------------------------------------------------------

fn state_mut(sys: &mut Rp2350System) -> &mut CpuState {
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn state(sys: &Rp2350System) -> &CpuState {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

/// Load `insns` (32-bit words as halfword pairs) + `B .` at CODE_BASE with
/// the FPU enabled, let `setup` seed registers, then retire every
/// instruction. Panics if the core halts.
fn run(insns: &[(u16, u16)], setup: impl FnOnce(&mut Rp2350System)) -> Rp2350System {
    let mut sys = boot(insns);
    sys.scs0.write(0xD88, CPACR_FULL);
    setup(&mut sys);
    for i in 0..insns.len() {
        assert!(sys.step_one(), "insn {i} halted: {:?}", sys.halt_reason());
    }
    assert_eq!(
        state(&sys).reg.pc(),
        CODE_BASE + 4 * insns.len() as u32,
        "PC after the program"
    );
    sys
}

fn boot(insns: &[(u16, u16)]) -> Rp2350System {
    let mut bytes = Vec::new();
    for &(hw1, hw2) in insns {
        bytes.extend_from_slice(&hw1.to_le_bytes());
        bytes.extend_from_slice(&hw2.to_le_bytes());
    }
    bytes.extend_from_slice(&0xE7FEu16.to_le_bytes());
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(CODE_BASE, &bytes);
    let st = state_mut(&mut sys);
    st.reg.set_pc(CODE_BASE);
    st.reg.set_sp_main(STACK_TOP);
    st.reg.set_lr(0xFFFF_FFFF);
    sys
}

fn mem(sys: &Rp2350System, addr: u32) -> u32 {
    sys.bus.sram().read32(addr).expect("sram word")
}

fn set_mem(sys: &mut Rp2350System, addr: u32, words: &[u32]) {
    let mut bytes = Vec::new();
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    sys.bus.sram_mut().load(addr, &bytes);
}

fn s(sys: &Rp2350System, i: usize) -> u32 {
    state(sys).reg.s[i]
}

fn r(sys: &Rp2350System, i: u8) -> u32 {
    state(sys).reg.read_reg(i)
}

/// Run one single-operand FP instruction for each `(input, expected)` pair,
/// seeding `src` and checking `dst` bit-exactly.
#[track_caller]
fn check_unary(insn: (u16, u16), dst: usize, src: usize, cases: &[(u32, u32)]) {
    for &(input, want) in cases {
        let sys = run(&[insn], |sys| {
            let st = state_mut(sys);
            st.reg.s[dst] = 0xDEAD_BEEF;
            st.reg.s[src] = input;
        });
        assert_eq!(
            s(&sys, dst),
            want,
            "{:04X} {:04X}: input {input:#010X} → got {:#010X}, want {want:#010X}",
            insn.0,
            insn.1,
            s(&sys, dst)
        );
    }
}

// ---------------------------------------------------------------------------
// Execution: loads / stores
// ---------------------------------------------------------------------------

#[test]
fn exec_vldr_vstr_64_word_order_and_offsets() {
    let sys = run(
        &[
            (0xED91, 0x3B02), // vldr d3, [r1, #8]
            (0xED12, 0xFBFF), // vldr d15, [r2, #-1020]
            (0xED8D, 0x7B04), // vstr d7, [sp, #16]
        ],
        |sys| {
            set_mem(sys, DATA, &[0x1111_1111, QNAN_A]);
            set_mem(sys, DATA + 0x400, &[NEG_ZERO, SNAN]);
            let st = state_mut(sys);
            st.reg.r[1] = DATA - 8;
            st.reg.r[2] = DATA + 0x400 + 1020;
            st.reg.s[14] = 0xAAAA_0001;
            st.reg.s[15] = 0xBBBB_0002;
        },
    );
    // Low word → S(2d), high word → S(2d+1).
    assert_eq!((s(&sys, 6), s(&sys, 7)), (0x1111_1111, QNAN_A));
    assert_eq!((s(&sys, 30), s(&sys, 31)), (NEG_ZERO, SNAN));
    assert_eq!(mem(&sys, STACK_TOP + 16), 0xAAAA_0001);
    assert_eq!(mem(&sys, STACK_TOP + 20), 0xBBBB_0002);
    assert_eq!(r(&sys, 1), DATA - 8, "no writeback");
}

#[test]
fn exec_vldr_64_pc_relative() {
    // vldr d1, [pc, #8] at CODE_BASE: base = Align(PC + 4, 4) = CODE_BASE + 4,
    // so the literal is at CODE_BASE + 12.
    let sys = run(&[(0xED9F, 0x1B02)], |sys| {
        set_mem(sys, CODE_BASE + 12, &[0x3F80_0000, 0xC000_0000]);
    });
    assert_eq!((s(&sys, 2), s(&sys, 3)), (0x3F80_0000, 0xC000_0000));
}

#[test]
fn exec_vldm_single_ia_db_and_writeback() {
    let sys = run(
        &[
            (0xEC90, 0x0A04), // vldmia r0, {s0-s3}
            (0xECF1, 0xFA01), // vldmia r1!, {s31}
            (0xED32, 0x2A02), // vldmdb r2!, {s4-s5}
        ],
        |sys| {
            set_mem(sys, DATA, &[1, 2, 3, 4, 5, 6, 7]);
            let st = state_mut(sys);
            st.reg.r[0] = DATA;
            st.reg.r[1] = DATA + 16;
            st.reg.r[2] = DATA + 28;
        },
    );
    assert_eq!(
        (s(&sys, 0), s(&sys, 1), s(&sys, 2), s(&sys, 3)),
        (1, 2, 3, 4)
    );
    assert_eq!(r(&sys, 0), DATA, "IA without ! keeps Rn");
    assert_eq!(s(&sys, 31), 5);
    assert_eq!(r(&sys, 1), DATA + 20);
    // DB: loads from Rn-8 ascending, Rn -= 8.
    assert_eq!((s(&sys, 4), s(&sys, 5)), (6, 7));
    assert_eq!(r(&sys, 2), DATA + 20);
}

#[test]
fn exec_vstm_double_and_vpush_vpop_roundtrip() {
    let sys = run(
        &[
            (0xECA0, 0x0B20), // vstmia r0!, {d0-d15}
            (0xED2D, 0x8B10), // vpush {d8-d15}
            (0xECBD, 0x8B02), // vpop {d8}
            (0xECBD, 0x0A01), // vpop {s0}
        ],
        |sys| {
            let st = state_mut(sys);
            for i in 0..32 {
                st.reg.s[i] = 0x4000_0000 | i as u32;
            }
            st.reg.s[16] = NEG_ZERO;
            st.reg.s[17] = SNAN;
            st.reg.r[0] = DATA;
        },
    );
    for i in 0..32u32 {
        let want = match i {
            16 => NEG_ZERO,
            17 => SNAN,
            _ => 0x4000_0000 | i,
        };
        assert_eq!(mem(&sys, DATA + 4 * i), want, "vstmia word {i}");
    }
    assert_eq!(r(&sys, 0), DATA + 128);
    // vpush {d8-d15}: SP -= 64, S16..S31 stored ascending.
    let pushed = STACK_TOP - 64;
    assert_eq!(mem(&sys, pushed), NEG_ZERO);
    assert_eq!(mem(&sys, pushed + 4), SNAN);
    assert_eq!(mem(&sys, pushed + 60), 0x4000_001F);
    // vpop {d8} restores S16/S17 bit-exactly, vpop {s0} takes the next word
    // (the old S18).
    assert_eq!((s(&sys, 16), s(&sys, 17)), (NEG_ZERO, SNAN));
    assert_eq!(s(&sys, 0), 0x4000_0012);
    assert_eq!(r(&sys, 13), pushed + 12);
}

#[test]
fn exec_fstmx_fldmx_skip_the_extra_word() {
    let sys = run(
        &[
            (0xECA0, 0x2B05), // fstmiax r0!, {d2-d3}
            (0xED31, 0x2B03), // fldmdbx r1!, {d2}
        ],
        |sys| {
            set_mem(sys, DATA, &[0xCAFE_0000; 5]);
            set_mem(sys, DATA + 0x100, &[0x10, 0x20, 0x30]);
            let st = state_mut(sys);
            st.reg.r[0] = DATA;
            st.reg.r[1] = DATA + 0x10C;
            st.reg.s[4] = 4;
            st.reg.s[5] = 5;
            st.reg.s[6] = 6;
            st.reg.s[7] = 7;
        },
    );
    assert_eq!(
        (0..5).map(|i| mem(&sys, DATA + 4 * i)).collect::<Vec<_>>(),
        vec![4, 5, 6, 7, 0xCAFE_0000],
        "FSTMX stores the D registers; the format word is left untouched"
    );
    assert_eq!(r(&sys, 0), DATA + 20, "writeback covers imm8 words");
    assert_eq!((s(&sys, 4), s(&sys, 5)), (0x10, 0x20));
    assert_eq!(r(&sys, 1), DATA + 0x100);
}

// ---------------------------------------------------------------------------
// Execution: register transfers
// ---------------------------------------------------------------------------

#[test]
fn exec_vmov_two_registers_bit_exact() {
    let sys = run(
        &[
            (0xEC51, 0x0B10), // vmov r0, r1, d0
            (0xEC43, 0x2B1F), // vmov d15, r2, r3
            (0xEC55, 0x4A10), // vmov r4, r5, s0, s1
            (0xEC47, 0x6A1E), // vmov s28, s29, r6, r7
        ],
        |sys| {
            let st = state_mut(sys);
            st.reg.s[0] = SNAN;
            st.reg.s[1] = NEG_ZERO;
            st.reg.r[2] = QNAN_A;
            st.reg.r[3] = QNAN_B;
            st.reg.r[6] = 0x1234_5678;
            st.reg.r[7] = 0x9ABC_DEF0;
        },
    );
    assert_eq!((r(&sys, 0), r(&sys, 1)), (SNAN, NEG_ZERO));
    assert_eq!((s(&sys, 30), s(&sys, 31)), (QNAN_A, QNAN_B));
    assert_eq!((r(&sys, 4), r(&sys, 5)), (SNAN, NEG_ZERO));
    assert_eq!((s(&sys, 28), s(&sys, 29)), (0x1234_5678, 0x9ABC_DEF0));
}

#[test]
fn exec_vmov_scalar() {
    let sys = run(
        &[
            (0xEE2F, 0x2B10), // vmov.32 d15[1], r2
            (0xEE30, 0x3B10), // vmov.32 r3, d0[1]
        ],
        |sys| {
            let st = state_mut(sys);
            st.reg.r[2] = SNAN;
            st.reg.s[1] = NEG_ZERO;
        },
    );
    assert_eq!(s(&sys, 31), SNAN);
    assert_eq!(r(&sys, 3), NEG_ZERO);
}

// ---------------------------------------------------------------------------
// Execution: conversions
// ---------------------------------------------------------------------------

#[test]
fn exec_vcvt_fixed_to_float() {
    // vcvt.f32.s32 s0, s0, #16
    check_unary(
        (0xEEBA, 0x0AC8),
        0,
        0,
        &[
            (0xFFFF_8000, f(-0.5)),
            (0x0001_8000, f(1.5)),
            (0, 0), // +0.0, never -0.0
            (0x8000_0000, f(-32768.0)),
        ],
    );
    // vcvt.f32.u32 s1, s1, #1: 0xFFFF_FFFF / 2 = 2147483647.5 → RN → 2^31.
    check_unary(
        (0xEEFB, 0x0AEF),
        1,
        1,
        &[(0xFFFF_FFFF, f(2_147_483_648.0)), (3, f(1.5))],
    );
    // vcvt.f32.s16 s2, s2, #16: only the low halfword is the operand.
    check_unary(
        (0xEEBA, 0x1A40),
        2,
        2,
        &[(0xABCD_8000, f(-0.5)), (0xFFFF_4000, f(0.25))],
    );
    // vcvt.f32.u16 s3, s3, #1. Operands with bit 15 set pin the unsigned
    // zero-extension (a signed/unsigned mix-up would sign-extend them to a
    // negative value).
    check_unary(
        (0xEEFB, 0x1A67),
        3,
        3,
        &[
            (0xFFFF_0003, f(1.5)),
            (0x0000_8001, f(16_384.5)),
            (0xABCD_FFFF, f(32_767.5)),
            (0x0000_8000, f(16_384.0)),
        ],
    );
    // vcvt.f32.s16 s2, s2, #16 with the same bit-15 operands → negative.
    check_unary(
        (0xEEBA, 0x1A40),
        2,
        2,
        &[
            (0x0000_8001, f(-32_767.0 / 65_536.0)),
            (0x0000_FFFF, f(-1.0 / 65_536.0)),
        ],
    );
    // 0x0100_0001 (2^24 + 1) with 0 frac bits → ties-to-even at f32
    // precision: vcvt.f32.s32 s0, s0, #32 scales by 2^-32 exactly, so
    // check an odd 25-bit value rounds to even: (2^24+1)·2^-32 → 2^-8.
    check_unary((0xEEBA, 0x0AC0), 0, 0, &[(0x0100_0001, f(1.0 / 256.0))]);
}

#[test]
fn exec_vcvt_float_to_fixed_rtz_saturating() {
    // vcvt.s32.f32 s4, s4, #32
    check_unary(
        (0xEEBE, 0x2AC0),
        4,
        4,
        &[
            (f(0.25), 0x4000_0000),
            (f(1.0), 0x7FFF_FFFF),
            (f(-1.0), 0x8000_0000),
            (f(-0.25), 0xC000_0000),
            (QNAN_A, 0),
            (SNAN, 0),
            (f(f32::INFINITY), 0x7FFF_FFFF),
            (NEG_ZERO, 0),
        ],
    );
    // vcvt.u32.f32 s5, s5, #8
    check_unary(
        (0xEEFF, 0x2ACC),
        5,
        5,
        &[
            (f(-1.0), 0),
            (f(1.999), 511),
            (f(f32::NEG_INFINITY), 0),
            (f(1e30), 0xFFFF_FFFF),
        ],
    );
    // vcvt.s16.f32 s6, s6, #4: result sign-extended to 32 bits.
    check_unary(
        (0xEEBE, 0x3A46),
        6,
        6,
        &[
            (f(-1.03125), 0xFFFF_FFF0), // -16.5 → RTZ -16
            (f(5000.0), 0x0000_7FFF),
            (f(-5000.0), 0xFFFF_8000),
        ],
    );
    // vcvt.u16.f32 s31, s31, #16: zero-extended.
    check_unary(
        (0xEEFF, 0xFA40),
        31,
        31,
        &[(f(0.5), 0x0000_8000), (f(1.0), 0x0000_FFFF), (f(-0.5), 0)],
    );
}

#[test]
fn exec_vcvtr_uses_round_to_nearest_even() {
    // vcvtr.s32.f32 s0, s1 (FPSCR.RMode = RN at reset; other modes: vfp_fpscr.rs)
    check_unary(
        (0xEEBD, 0x0A60),
        0,
        1,
        &[
            (f(2.5), 2),
            (f(3.5), 4),
            (f(-2.5), (-2i32) as u32),
            (f(-2.6), (-3i32) as u32),
            (f(3e9), 0x7FFF_FFFF),
            (QNAN_A, 0),
        ],
    );
    // vcvtr.u32.f32 s31, s0
    check_unary(
        (0xEEFC, 0xFA40),
        31,
        0,
        &[
            (f(-0.4), 0),
            (f(-0.6), 0),
            (f(4_294_967_040.0), 4_294_967_040),
        ],
    );
}

#[test]
fn exec_vcvt_directed_rounding_to_integer() {
    // vcvta.s32.f32 s0, s1 (ties away)
    check_unary(
        (0xFEBC, 0x0AE0),
        0,
        1,
        &[
            (f(-2.5), (-3i32) as u32),
            (f(2.5), 3),
            (f(2.4), 2),
            (SNAN, 0),
        ],
    );
    // vcvtn.u32.f32 s2, s3 (ties even)
    check_unary((0xFEBD, 0x1A61), 2, 3, &[(f(2.5), 2), (f(3.5), 4)]);
    // vcvtp.s32.f32 s4, s31 (+inf)
    check_unary(
        (0xFEBE, 0x2AEF),
        4,
        31,
        &[
            (f(1.1), 2),
            (f(-1.9), (-1i32) as u32),
            (f(3e9), 0x7FFF_FFFF),
        ],
    );
    // vcvtm.u32.f32 s31, s5 (-inf)
    check_unary(
        (0xFEFF, 0xFA62),
        31,
        5,
        &[(f(1.9), 1), (f(-0.5), 0), (QNAN_B, 0)],
    );
}

#[test]
fn exec_vcvtb_vcvtt_half_precision() {
    // vcvtb.f32.f16 s0, s1: low half of s1.
    check_unary(
        (0xEEB2, 0x0A60),
        0,
        1,
        &[
            (0xDEAD_3C00, f(1.0)),
            (0x0000_8000, NEG_ZERO),
            (0x0000_0001, f(2f32.powi(-24))), // smallest subnormal
            (0x0000_7C00, f(f32::INFINITY)),
            (0x0000_7C01, 0x7FC0_2000), // sNaN → quieted, payload kept
            (0x0000_FE00, 0xFFC0_0000),
            (0x0000_7BFF, f(65504.0)),
        ],
    );
    // vcvtt.f32.f16 s2, s3: high half of s3.
    check_unary((0xEEB2, 0x1AE1), 2, 3, &[(0xC000_1234, f(-2.0))]);

    // vcvtb.f16.f32 s4, s5: writes s4[15:0], keeps s4[31:16].
    let cases: &[(u32, u16)] = &[
        (f(1.0), 0x3C00),
        (f(65520.0), 0x7C00),              // halfway above max → ties-even → inf
        (f(65519.0), 0x7BFF),              // below halfway → max finite
        (f(1.0 + 2f32.powi(-11)), 0x3C00), // tie → even
        (f(1.0 + 3.0 * 2f32.powi(-11)), 0x3C02), // tie → even (up)
        (f(2f32.powi(-25)), 0x0000),       // tie with 0 → even (0)
        (f(1.5 * 2f32.powi(-25)), 0x0001), // above tie → min subnormal
        (f(2f32.powi(-14)), 0x0400),       // min normal
        (f(2f32.powi(-14) - 2f32.powi(-25)), 0x0400), // rounds up into normal
        (NEG_ZERO, 0x8000),
        (f(f32::NEG_INFINITY), 0xFC00),
        (SNAN, 0x7E00),
        (0xFFC0_2000, 0xFE01),
        (f(1e-10), 0x0000),
    ];
    for &(input, want) in cases {
        let sys = run(&[(0xEEB3, 0x2A62)], |sys| {
            let st = state_mut(sys);
            st.reg.s[4] = 0xAAAA_5555;
            st.reg.s[5] = input;
        });
        assert_eq!(
            s(&sys, 4),
            0xAAAA_0000 | want as u32,
            "vcvtb.f16.f32 of {input:#010X}"
        );
    }
    // vcvtt.f16.f32 s31, s30: writes s31[31:16], keeps s31[15:0].
    let sys = run(&[(0xEEF3, 0xFACF)], |sys| {
        let st = state_mut(sys);
        st.reg.s[31] = 0x1234_5678;
        st.reg.s[30] = NEG_ZERO;
    });
    assert_eq!(s(&sys, 31), 0x8000_5678);
}

// ---------------------------------------------------------------------------
// Execution: round to integral
// ---------------------------------------------------------------------------

#[test]
fn exec_vrint_all_modes() {
    let common_specials = [
        (SNAN, 0x7FC0_0001),
        (QNAN_B, QNAN_B),
        (f(f32::INFINITY), f(f32::INFINITY)),
        (NEG_ZERO, NEG_ZERO),
        (f(1e20), f(1e20)),
    ];
    let with = |extra: &[(u32, u32)]| {
        let mut v = extra.to_vec();
        v.extend_from_slice(&common_specials);
        v
    };
    // vrintr.f32 s0, s1 (FPSCR → RN)
    check_unary(
        (0xEEB6, 0x0A60),
        0,
        1,
        &with(&[(f(2.5), f(2.0)), (f(-0.5), NEG_ZERO), (f(3.5), f(4.0))]),
    );
    // vrintz.f32 s2, s3
    check_unary(
        (0xEEB6, 0x1AE1),
        2,
        3,
        &with(&[(f(-1.7), f(-1.0)), (f(-0.7), NEG_ZERO), (f(1.7), f(1.0))]),
    );
    // vrintx.f32 s4, s5
    check_unary((0xEEB7, 0x2A62), 4, 5, &with(&[(f(3.5), f(4.0))]));
    // vrinta.f32 s0, s1
    check_unary(
        (0xFEB8, 0x0A60),
        0,
        1,
        &with(&[
            (f(2.5), f(3.0)),
            (f(-2.5), f(-3.0)),
            (f(-0.3), NEG_ZERO),
            (f(0.5), f(1.0)),
        ]),
    );
    // vrintn.f32 s31, s30
    check_unary(
        (0xFEF9, 0xFA4F),
        31,
        30,
        &with(&[(f(2.5), f(2.0)), (f(-0.5), NEG_ZERO)]),
    );
    // vrintp.f32 s2, s3
    check_unary(
        (0xFEBA, 0x1A61),
        2,
        3,
        &with(&[(f(1.1), f(2.0)), (f(-0.5), NEG_ZERO), (f(-1.5), f(-1.0))]),
    );
    // vrintm.f32 s4, s5
    check_unary(
        (0xFEBB, 0x2A62),
        4,
        5,
        &with(&[(f(-1.1), f(-2.0)), (f(0.5), 0), (f(1.5), f(1.0))]),
    );
}

// ---------------------------------------------------------------------------
// Execution: VSEL / VMAXNM / VMINNM
// ---------------------------------------------------------------------------

#[test]
fn exec_vsel_conditions() {
    // (insn, dst, sn, sm, (n, z, c, v), take_sn)
    type Flags = (bool, bool, bool, bool);
    type Case = ((u16, u16), usize, usize, usize, Flags, bool);
    let cases: &[Case] = &[
        ((0xFE00, 0x0A81), 0, 1, 2, (false, true, false, false), true), // eq
        ((0xFE00, 0x0A81), 0, 1, 2, (false, false, true, true), false),
        ((0xFE52, 0x1A22), 3, 4, 5, (false, false, false, true), true), // vs
        ((0xFE52, 0x1A22), 3, 4, 5, (true, true, true, false), false),
        (
            (0xFE6F, 0xFA2E),
            31,
            30,
            29,
            (true, false, false, true),
            true,
        ), // ge
        (
            (0xFE6F, 0xFA2E),
            31,
            30,
            29,
            (true, false, false, false),
            false,
        ),
        (
            (0xFE33, 0x3A84),
            6,
            7,
            8,
            (false, false, false, false),
            true,
        ), // gt
        (
            (0xFE33, 0x3A84),
            6,
            7,
            8,
            (false, true, false, false),
            false,
        ),
        (
            (0xFE33, 0x3A84),
            6,
            7,
            8,
            (true, false, false, false),
            false,
        ),
    ];
    for &(insn, sd, sn, sm, (n, z, c, v), take_sn) in cases {
        let sys = run(&[insn], |sys| {
            let st = state_mut(sys);
            st.reg.s[sn] = SNAN;
            st.reg.s[sm] = NEG_ZERO;
            st.reg.apsr.n = n;
            st.reg.apsr.z = z;
            st.reg.apsr.c = c;
            st.reg.apsr.v = v;
        });
        let want = if take_sn { SNAN } else { NEG_ZERO };
        assert_eq!(s(&sys, sd), want, "{insn:04X?} flags {:?}", (n, z, c, v));
    }
}

#[test]
fn exec_vmaxnm_vminnm_ieee754_2008() {
    // (a, b, max, min)
    let cases: &[(u32, u32, u32, u32)] = &[
        (f(1.0), f(2.0), f(2.0), f(1.0)),
        (f(-3.0), f(f32::NEG_INFINITY), f(-3.0), f(f32::NEG_INFINITY)),
        // A single quiet NaN yields the other operand.
        (f(1.0), QNAN_A, f(1.0), f(1.0)),
        (QNAN_B, f(-7.0), f(-7.0), f(-7.0)),
        (QNAN_A, f(f32::INFINITY), f(f32::INFINITY), f(f32::INFINITY)),
        // Two quiet NaNs → the first one.
        (QNAN_A, QNAN_B, QNAN_A, QNAN_A),
        // A signalling NaN is quieted and returned.
        (SNAN, f(1.0), 0x7FC0_0001, 0x7FC0_0001),
        (f(1.0), SNAN, 0x7FC0_0001, 0x7FC0_0001),
        (QNAN_A, SNAN, 0x7FC0_0001, 0x7FC0_0001),
        // Signed zeros: max(+0,-0) = +0, min = -0, in either order.
        (0, NEG_ZERO, 0, NEG_ZERO),
        (NEG_ZERO, 0, 0, NEG_ZERO),
        (NEG_ZERO, NEG_ZERO, NEG_ZERO, NEG_ZERO),
    ];
    for &(a, b, max, min) in cases {
        let sys = run(
            &[
                (0xFE80, 0x0A81), // vmaxnm.f32 s0, s1, s2
                (0xFECF, 0xFA6E), // vminnm.f32 s31, s30, s29
            ],
            |sys| {
                let st = state_mut(sys);
                st.reg.s[1] = a;
                st.reg.s[2] = b;
                st.reg.s[30] = a;
                st.reg.s[29] = b;
            },
        );
        assert_eq!(s(&sys, 0), max, "vmaxnm({a:#010X}, {b:#010X})");
        assert_eq!(s(&sys, 31), min, "vminnm({a:#010X}, {b:#010X})");
    }
}

// ---------------------------------------------------------------------------
// IT blocks
// ---------------------------------------------------------------------------

/// The T = 1 ARMv8 FP instructions are UNPREDICTABLE inside an IT block.
/// Pin the emulator's documented choice (`cpu::fp` module docs): they are
/// not trapped but follow the IT condition like any other instruction.
#[test]
fn t1_fp_in_it_block_follows_the_it_condition() {
    // it eq ; vmaxnm.f32 s0, s1, s2 ; nop — packed as halfwords.
    let prog = [(0xBF08, 0xFE80), (0x0A81, 0xBF00)];
    for (z, want) in [(true, f(2.0)), (false, 0xDEAD_BEEF)] {
        let mut sys = boot(&prog);
        sys.scs0.write(0xD88, CPACR_FULL);
        let st = state_mut(&mut sys);
        st.reg.s[0] = 0xDEAD_BEEF;
        st.reg.s[1] = f(1.0);
        st.reg.s[2] = f(2.0);
        st.reg.apsr.z = z;
        for _ in 0..3 {
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
        }
        assert_eq!(s(&sys, 0), want, "Z = {z}");
        assert_eq!(state(&sys).reg.pc(), CODE_BASE + 8);
        assert_eq!(state(&sys).reg.it_state, 0, "IT block finished");
    }
}

// ---------------------------------------------------------------------------
// CPACR gate
// ---------------------------------------------------------------------------

#[test]
fn new_fp_instructions_fault_with_fpu_disabled() {
    use std::collections::BTreeSet;
    // One (or more) word per FPv5-SP-D16 completeness kind, including every
    // addressing / rounding sub-form that takes a different execute path.
    let cases: &[((u16, u16), InsnKind)] = &[
        ((0xED91, 0x0B00), InsnKind::Vldr64),         // vldr d0, [r1]
        ((0xED9F, 0x1B02), InsnKind::Vldr64),         // vldr d1, [pc, #8]
        ((0xED81, 0x0B00), InsnKind::Vstr64),         // vstr d0, [r1]
        ((0xEC91, 0x0A04), InsnKind::Vldm),           // vldmia r1, {s0-s3}
        ((0xECB1, 0x0B04), InsnKind::Vldm),           // vldmia r1!, {d0-d1}
        ((0xED31, 0x1B04), InsnKind::Vldm),           // vldmdb r1!, {d1-d2}
        ((0xECBD, 0x8B02), InsnKind::Vldm),           // vpop {d8}
        ((0xECBD, 0x0A01), InsnKind::Vldm),           // vpop {s0}
        ((0xEC91, 0x0B21), InsnKind::Vldm),           // fldmiax r1, {d0-d15}
        ((0xECC1, 0x0A02), InsnKind::Vstm),           // vstmia r1, {s1-s2}
        ((0xED2D, 0x8B10), InsnKind::Vstm),           // vpush {d8-d15}
        ((0xED2D, 0x8A10), InsnKind::Vstm),           // vpush {s16-s31}
        ((0xECA1, 0x2B05), InsnKind::Vstm),           // fstmiax r1!, {d2-d3}
        ((0xEC51, 0x0B10), InsnKind::Vmov2),          // vmov r0, r1, d0
        ((0xEC47, 0x6A1F), InsnKind::Vmov2),          // vmov s30, s31, r6, r7
        ((0xEE00, 0x1B10), InsnKind::VmovSingleReg),  // vmov.32 d0[0], r1
        ((0xEE30, 0x3B10), InsnKind::VmovSingleReg),  // vmov.32 r3, d0[1]
        ((0xEEBA, 0x0AC8), InsnKind::VcvtFixed),      // vcvt.f32.s32 s0, s0, #16
        ((0xEEFF, 0x2ACC), InsnKind::VcvtFixed),      // vcvt.u32.f32 s5, s5, #8
        ((0xEEBD, 0x0A60), InsnKind::VcvtF32ToIntRm), // vcvtr.s32.f32 s0, s1
        ((0xEEFC, 0xFA40), InsnKind::VcvtF32ToIntRm), // vcvtr.u32.f32 s31, s0
        ((0xFEBC, 0x0AE0), InsnKind::VcvtF32ToIntRm), // vcvta.s32.f32 s0, s1
        ((0xFEBD, 0x1A61), InsnKind::VcvtF32ToIntRm), // vcvtn.u32.f32 s2, s3
        ((0xFEBE, 0x2AEF), InsnKind::VcvtF32ToIntRm), // vcvtp.s32.f32 s4, s31
        ((0xFEFF, 0xFA62), InsnKind::VcvtF32ToIntRm), // vcvtm.u32.f32 s31, s5
        ((0xEEB6, 0x0A60), InsnKind::VrintF32),       // vrintr.f32 s0, s1
        ((0xEEB6, 0x1AE1), InsnKind::VrintF32),       // vrintz.f32 s2, s3
        ((0xEEB7, 0x2A62), InsnKind::VrintF32),       // vrintx.f32 s4, s5
        ((0xFEB8, 0x0A60), InsnKind::VrintF32),       // vrinta.f32 s0, s1
        ((0xFEBB, 0x2A62), InsnKind::VrintF32),       // vrintm.f32 s4, s5
        ((0xEEB2, 0x0A60), InsnKind::VcvtHalf),       // vcvtb.f32.f16 s0, s1
        ((0xEEF3, 0xFACF), InsnKind::VcvtHalf),       // vcvtt.f16.f32 s31, s30
        ((0xFE00, 0x0A81), InsnKind::VselF32),        // vseleq.f32 s0, s1, s2
        ((0xFE80, 0x0A81), InsnKind::VmaxnmF32),      // vmaxnm.f32 s0, s1, s2
        ((0xFECF, 0xFA6E), InsnKind::VminnmF32),      // vminnm.f32 s31, s30, s29
    ];
    // Every kind the FPv5-SP-D16 completeness work added is covered.
    let want: BTreeSet<InsnKind> = [
        InsnKind::Vldr64,
        InsnKind::Vstr64,
        InsnKind::Vldm,
        InsnKind::Vstm,
        InsnKind::Vmov2,
        InsnKind::VmovSingleReg,
        InsnKind::VcvtFixed,
        InsnKind::VcvtF32ToIntRm,
        InsnKind::VrintF32,
        InsnKind::VcvtHalf,
        InsnKind::VselF32,
        InsnKind::VmaxnmF32,
        InsnKind::VminnmF32,
    ]
    .into();
    let covered: BTreeSet<InsnKind> = cases.iter().map(|&(_, k)| k).collect();
    assert_eq!(covered, want);
    for &(insn, kind) in cases {
        assert_eq!(d(insn.0, insn.1).kind(), kind, "{insn:04X?}");
        let mut sys = boot(&[insn]);
        // This test pins *non-retirement* of the faulting instruction, so
        // stop before the NOCP UsageFault is delivered (delivery would
        // stack a frame and move SP by design).
        sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        let st = state_mut(&mut sys);
        st.reg.r[1] = DATA;
        for i in 0..32 {
            st.reg.s[i] = 0x1111_1111 * (i as u32 % 15 + 1);
        }
        let before = state(&sys).clone();
        assert!(!sys.step_one(), "{insn:04X?} must fault");
        let reason = sys.halt_reason().unwrap_or("");
        assert!(reason.contains("NoCoprocessor"), "{insn:04X?}: {reason}");
        let after = state(&sys);
        assert_eq!(after.reg.sp_main(), STACK_TOP, "{insn:04X?}: SP moved");
        assert_eq!(after.reg.r, before.reg.r, "{insn:04X?}: core regs changed");
        assert_eq!(after.reg.s, before.reg.s, "{insn:04X?}: S regs changed");
        assert_eq!(mem(&sys, DATA), 0, "{insn:04X?}: memory written");
        assert_eq!(mem(&sys, STACK_TOP - 4), 0, "{insn:04X?}: stack written");
    }
}

#[test]
fn fp_execution_sets_fpca_for_new_instructions() {
    let sys = run(&[(0xEC51, 0x0B10)], |_| {}); // vmov r0, r1, d0
    assert_ne!(state(&sys).reg.control() & 0x4, 0, "CONTROL.FPCA");
}
