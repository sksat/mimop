//! FPU PoC step F1 — end-to-end VFP (FPv5-SP single-precision) execution on
//! the full `Rp2350System`.
//!
//! These tests hand-assemble small VFP instruction streams into SRAM, park
//! core0's PC at the start, and step the system. Because the program runs
//! over the real `SystemBus`, the CPACR enforcement path is exercised exactly
//! as a Pico 2 firmware would hit it: the firmware itself programs CPACR via
//! an MMIO `STR` before issuing any VFP instruction.
//!
//! Observation is by reading the live S register file / FPSCR off core0 and
//! reading stored words back out of SRAM — no toolchain dependency, so the
//! suite is robust in CI (mirrors the hand-encoded system_e2e pattern).
//!
//! The tests here pin the round-to-nearest datapath on hand-picked
//! operands. FPSCR fidelity (RMode, FZ, DN, AHP, the cumulative exception
//! flags, ARM NaN propagation) is covered by `tests/vfp_fpscr.rs`.
//! Bit-exact guarantees apply to VMOV/VLDR/VSTR and the VMOV modified
//! immediate as well as the arithmetic. Double precision
//! (CP11) is unsupported. FP context stacking is supported: executing any
//! VFP instruction sets CONTROL.FPCA, so an exception taken mid-FP
//! allocates the extended (FType=0) frame and S0-S15/FPSCR survive the
//! handler — saved lazily by the handler's first FP instruction with the
//! reset FPCCR.LSPEN = 1 (`tests/fp_lazy.rs`), eagerly at entry with
//! LSPEN = 0. See `fp_context_preserved_across_timer_irq` below.

use mimop_core::time::Tick;
use mimop_rp2350::system::{CpuCore, Rp2350System};

const CODE_BASE: u32 = 0x2000_0000;
const STACK_TOP: u32 = 0x2008_0000;
const DATA_BASE: u32 = 0x2000_4000;

// CPACR (SCB) MMIO address and the CP10/CP11 full-access pattern.
const CPACR_ADDR: u32 = 0xE000_ED88;
const CPACR_FULL: u32 = 0x00F0_0000;

// --- Minimal Thumb-2 assembler (halfword pairs, little-endian) ------------

fn push32(out: &mut Vec<u16>, hw1: u16, hw2: u16) {
    out.push(hw1);
    out.push(hw2);
}

/// MOVW Rd, #imm16 (T3).
fn movw(out: &mut Vec<u16>, rd: u8, imm16: u16) {
    let imm4 = (imm16 >> 12) & 0xF;
    let i = (imm16 >> 11) & 1;
    let imm3 = (imm16 >> 8) & 0x7;
    let imm8 = imm16 & 0xFF;
    let hw1 = 0xF240 | (i << 10) | imm4;
    let hw2 = (imm3 << 12) | ((rd as u16) << 8) | imm8;
    push32(out, hw1, hw2);
}

/// MOVT Rd, #imm16 (T1).
fn movt(out: &mut Vec<u16>, rd: u8, imm16: u16) {
    let imm4 = (imm16 >> 12) & 0xF;
    let i = (imm16 >> 11) & 1;
    let imm3 = (imm16 >> 8) & 0x7;
    let imm8 = imm16 & 0xFF;
    let hw1 = 0xF2C0 | (i << 10) | imm4;
    let hw2 = (imm3 << 12) | ((rd as u16) << 8) | imm8;
    push32(out, hw1, hw2);
}

/// Load a full 32-bit constant into Rd via MOVW + MOVT.
fn load_imm32(out: &mut Vec<u16>, rd: u8, value: u32) {
    movw(out, rd, (value & 0xFFFF) as u16);
    movt(out, rd, (value >> 16) as u16);
}

/// STR Rt, [Rn, #0] (16-bit T1).
fn str_rt_rn0(out: &mut Vec<u16>, rt: u8, rn: u8) {
    out.push(0x6000 | ((rn as u16) << 3) | rt as u16);
}

/// VMOV Sn, Rt (core register -> single FP register).
fn vmov_sn_rt(out: &mut Vec<u16>, sn: u8, rt: u8) {
    let vn = (sn >> 1) as u16;
    let n = (sn & 1) as u16;
    let hw1 = 0xEE00 | vn;
    let hw2 = ((rt as u16) << 12) | 0x0A10 | (n << 7);
    push32(out, hw1, hw2);
}

/// VMOV Rt, Sn (single FP register -> core register).
fn vmov_rt_sn(out: &mut Vec<u16>, rt: u8, sn: u8) {
    let vn = (sn >> 1) as u16;
    let n = (sn & 1) as u16;
    let hw1 = 0xEE10 | vn;
    let hw2 = ((rt as u16) << 12) | 0x0A10 | (n << 7);
    push32(out, hw1, hw2);
}

/// Common encoder for the VFP three-register arithmetic ops; `op_hi` is the
/// {23,21,20} opcode bits already positioned in hw1 (0xEE30 VADD/VSUB, 0xEE20
/// VMUL, 0xEE80 VDIV) and `op6` selects the VADD/VSUB sibling (hw2[6]).
fn vfp_arith(out: &mut Vec<u16>, op_hi: u16, op6: u16, sd: u8, sn: u8, sm: u8) {
    let (vd, d) = ((sd >> 1) as u16, (sd & 1) as u16);
    let (vn, n) = ((sn >> 1) as u16, (sn & 1) as u16);
    let (vm, m) = ((sm >> 1) as u16, (sm & 1) as u16);
    let hw1 = op_hi | (d << 6) | vn;
    let hw2 = (vd << 12) | 0x0A00 | (n << 7) | (op6 << 6) | (m << 5) | vm;
    push32(out, hw1, hw2);
}

/// VADD.F32 Sd, Sn, Sm.
fn vadd_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE30, 0, sd, sn, sm);
}

/// VSUB.F32 Sd, Sn, Sm.
fn vsub_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE30, 1, sd, sn, sm);
}

/// VMUL.F32 Sd, Sn, Sm.
fn vmul_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE20, 0, sd, sn, sm);
}

/// VDIV.F32 Sd, Sn, Sm.
fn vdiv_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE80, 0, sd, sn, sm);
}

/// VMLA.F32 Sd, Sn, Sm — non-fused: Sd = Sd + Sn*Sm. opc=0x00, op6=0.
fn vmla_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE00, 0, sd, sn, sm);
}

/// VMLS.F32 Sd, Sn, Sm — non-fused: Sd = Sd - Sn*Sm. opc=0x00, op6=1.
fn vmls_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE00, 1, sd, sn, sm);
}

/// VNMUL.F32 Sd, Sn, Sm — non-fused: Sd = -(Sn*Sm). opc=0x20, op6=1.
fn vnmul_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE20, 1, sd, sn, sm);
}

/// VNMLA.F32 Sd, Sn, Sm — non-fused: Sd = -Sd - Sn*Sm. opc=0x10, op6=1.
/// Note the op6 polarity is OPPOSITE VMLA/VMLS (NMLS gets op6=0, NMLA op6=1).
fn vnmla_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE10, 1, sd, sn, sm);
}

/// VNMLS.F32 Sd, Sn, Sm — non-fused: Sd = -Sd + Sn*Sm. opc=0x10, op6=0.
fn vnmls_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE10, 0, sd, sn, sm);
}

/// VFMA.F32 Sd, Sn, Sm — fused: Sd = mul_add(Sn, Sm, Sd). opc=0xA0, op6=0.
fn vfma_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEEA0, 0, sd, sn, sm);
}

/// VFMS.F32 Sd, Sn, Sm — fused: Sd = mul_add(-Sn, Sm, Sd). opc=0xA0, op6=1.
fn vfms_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEEA0, 1, sd, sn, sm);
}

/// VFNMA.F32 Sd, Sn, Sm — fused: Sd = mul_add(-Sn, Sm, -Sd). opc=0x90, op6=1.
fn vfnma_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE90, 1, sd, sn, sm);
}

/// VFNMS.F32 Sd, Sn, Sm — fused: Sd = mul_add(Sn, Sm, -Sd). opc=0x90, op6=0.
fn vfnms_f32(out: &mut Vec<u16>, sd: u8, sn: u8, sm: u8) {
    vfp_arith(out, 0xEE90, 0, sd, sn, sm);
}

/// VMOV.F32 Sd, #imm8 (VFP modified immediate).
fn vmov_imm_f32(out: &mut Vec<u16>, sd: u8, imm8: u8) {
    let (vd, d) = ((sd >> 1) as u16, (sd & 1) as u16);
    let imm4h = ((imm8 >> 4) & 0xF) as u16;
    let imm4l = (imm8 & 0xF) as u16;
    let hw1 = 0xEEB0 | (d << 6) | imm4h;
    let hw2 = (vd << 12) | 0x0A00 | imm4l;
    push32(out, hw1, hw2);
}

/// VLDR.32 Sd, [Rn, #imm] (imm is a signed byte offset, multiple of 4).
fn vldr(out: &mut Vec<u16>, sd: u8, rn: u8, imm: i32) {
    let (vd, d) = ((sd >> 1) as u16, (sd & 1) as u16);
    let u = if imm >= 0 { 1u16 } else { 0u16 };
    let imm8 = ((imm.unsigned_abs()) / 4) as u16;
    let hw1 = 0xED10 | (u << 7) | (d << 6) | rn as u16;
    let hw2 = (vd << 12) | 0x0A00 | imm8;
    push32(out, hw1, hw2);
}

/// VSTR.32 Sd, [Rn, #imm].
fn vstr(out: &mut Vec<u16>, sd: u8, rn: u8, imm: i32) {
    let (vd, d) = ((sd >> 1) as u16, (sd & 1) as u16);
    let u = if imm >= 0 { 1u16 } else { 0u16 };
    let imm8 = ((imm.unsigned_abs()) / 4) as u16;
    let hw1 = 0xED00 | (u << 7) | (d << 6) | rn as u16;
    let hw2 = (vd << 12) | 0x0A00 | imm8;
    push32(out, hw1, hw2);
}

/// VMRS Rt, FPSCR.
fn vmrs(out: &mut Vec<u16>, rt: u8) {
    push32(out, 0xEEF1, ((rt as u16) << 12) | 0x0A10);
}

/// VMSR FPSCR, Rt.
fn vmsr(out: &mut Vec<u16>, rt: u8) {
    push32(out, 0xEEE1, ((rt as u16) << 12) | 0x0A10);
}

/// Common encoder for VCMP/VCMPE.F32 (two-register "other" group).
/// `opc2_low` selects the form (0x4 register / 0x5 compare-with-zero) and
/// `e` selects VCMPE (signaling). For the with-zero form `sm` is SBZ.
fn vcmp_common(out: &mut Vec<u16>, opc2_low: u16, e: u16, sd: u8, sm: u8) {
    let (vd, d) = ((sd >> 1) as u16, (sd & 1) as u16);
    let (vm, m) = ((sm >> 1) as u16, (sm & 1) as u16);
    let hw1 = 0xEEB0 | (d << 6) | opc2_low;
    let hw2 = (vd << 12) | 0x0A40 | (e << 7) | (m << 5) | vm;
    push32(out, hw1, hw2);
}

/// VCMP.F32 Sd, Sm.
fn vcmp_f32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vcmp_common(out, 0x4, 0, sd, sm);
}

/// VCMPE.F32 Sd, Sm (signaling).
fn vcmpe_f32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vcmp_common(out, 0x4, 1, sd, sm);
}

/// VCMP.F32 Sd, #0.0.
fn vcmp_zero_f32(out: &mut Vec<u16>, sd: u8) {
    vcmp_common(out, 0x5, 0, sd, 0);
}

/// Common encoder for VCVT integer↔float (two-register "other" group).
/// `opc2_low` is hw1[3:0] (0x8 = to-float, 0xC = to-uint, 0xD = to-sint) and
/// `op` is hw2[7] (to-float: 1 = signed source / 0 = unsigned; to-integer:
/// 1 = round-toward-zero (the only form decoded)). Encodings cross-checked
/// against arm-none-eabi-as: e.g. `vcvt.s32.f32 s0,s0` = EEBD 0AC0.
fn vcvt_common(out: &mut Vec<u16>, opc2_low: u16, op: u16, sd: u8, sm: u8) {
    let (vd, d) = ((sd >> 1) as u16, (sd & 1) as u16);
    let (vm, m) = ((sm >> 1) as u16, (sm & 1) as u16);
    let hw1 = 0xEEB0 | (d << 6) | opc2_low;
    let hw2 = (vd << 12) | 0x0A40 | (op << 7) | (m << 5) | vm;
    push32(out, hw1, hw2);
}

/// VCVT.S32.F32 Sd, Sm (float → signed int, round-toward-zero).
fn vcvt_s32_f32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vcvt_common(out, 0xD, 1, sd, sm);
}

/// VCVT.U32.F32 Sd, Sm (float → unsigned int, round-toward-zero).
fn vcvt_u32_f32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vcvt_common(out, 0xC, 1, sd, sm);
}

/// VCVT.F32.S32 Sd, Sm (signed int → float, round-to-nearest).
fn vcvt_f32_s32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vcvt_common(out, 0x8, 1, sd, sm);
}

/// VCVT.F32.U32 Sd, Sm (unsigned int → float, round-to-nearest).
fn vcvt_f32_u32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vcvt_common(out, 0x8, 0, sd, sm);
}

/// Common encoder for the two-register copy/unary "other" group (VMOV-reg /
/// VABS / VNEG / VSQRT). `opc2_low` is hw1[3:0] (0x0 for VMOV-reg/VABS,
/// 0x1 for VNEG/VSQRT) and `op` is hw2[7] (0 = VMOV-reg/VNEG, 1 = VABS/VSQRT).
/// Encodings cross-checked against arm-none-eabi-as: `vsqrt.f32 s0,s1` =
/// EEB1 0AE0, `vabs.f32 s0,s1` = EEB0 0AE0.
fn vfp_unary(out: &mut Vec<u16>, opc2_low: u16, op: u16, sd: u8, sm: u8) {
    let (vd, d) = ((sd >> 1) as u16, (sd & 1) as u16);
    let (vm, m) = ((sm >> 1) as u16, (sm & 1) as u16);
    let hw1 = 0xEEB0 | (d << 6) | opc2_low;
    let hw2 = (vd << 12) | 0x0A40 | (op << 7) | (m << 5) | vm;
    push32(out, hw1, hw2);
}

/// VMOV.F32 Sd, Sm (register copy).
fn vmov_reg_f32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vfp_unary(out, 0x0, 0, sd, sm);
}

/// VABS.F32 Sd, Sm.
fn vabs_f32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vfp_unary(out, 0x0, 1, sd, sm);
}

/// VNEG.F32 Sd, Sm.
fn vneg_f32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vfp_unary(out, 0x1, 0, sd, sm);
}

/// VSQRT.F32 Sd, Sm.
fn vsqrt_f32(out: &mut Vec<u16>, sd: u8, sm: u8) {
    vfp_unary(out, 0x1, 1, sd, sm);
}

/// MOVS Rd, #imm8 (16-bit T1).
fn movs_imm8(out: &mut Vec<u16>, rd: u8, imm8: u8) {
    out.push(0x2000 | ((rd as u16) << 8) | imm8 as u16);
}

/// B<cond> with a signed byte offset relative to (addr_of_branch + 4)
/// (16-bit T1). `offset` must be even and within +/-256.
fn bcc(out: &mut Vec<u16>, cond: u8, offset: i32) {
    let raw = ((offset >> 1) & 0xFF) as u16;
    out.push(0xD000 | ((cond as u16) << 8) | raw);
}

/// B . (self loop, 16-bit T2) — parks the core after the program.
fn b_dot(out: &mut Vec<u16>) {
    out.push(0xE7FE);
}

/// Emit the firmware CPACR-enable prologue (STR 0x00F00000 -> 0xE000ED88).
fn enable_cpacr_via_firmware(out: &mut Vec<u16>) {
    load_imm32(out, 0, CPACR_ADDR);
    load_imm32(out, 1, CPACR_FULL);
    str_rt_rn0(out, 1, 0);
}

// --- Test harness ---------------------------------------------------------

fn halfwords_to_bytes(hws: &[u16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(hws.len() * 2);
    for hw in hws {
        bytes.extend_from_slice(&hw.to_le_bytes());
    }
    bytes
}

/// Load a program into SRAM at `CODE_BASE`, set PC/SP, and return the system.
fn boot_program(hws: &[u16]) -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(CODE_BASE, &halfwords_to_bytes(hws));
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM");
    };
    state.reg.set_pc(CODE_BASE);
    state.reg.set_sp_main(STACK_TOP);
    state.reg.set_lr(0xFFFF_FFFF);
    sys
}

/// A VFP instruction executed with CPACR.CP10 denying access raises a NOCP
/// UsageFault (fault step F1). UsageFault is disabled at reset, so it
/// escalates to HardFault; with no vector table installed the handler
/// address is 0 (bit 0 clear) and the next step locks up. The instruction
/// must not retire: the stacked PC is the VFP instruction itself.
fn assert_nocp_delivered(sys: &mut Rp2350System, what: &str) {
    assert!(sys.step_one(), "{what}: the NOCP fault itself is delivered");
    assert_eq!(
        sys.scs0.cfsr(),
        mimop_rp2350::scs::cfsr::NOCP,
        "{what}: CFSR.NOCP"
    );
    assert_eq!(sys.scs0.vectactive(), 3, "{what}: escalated to HardFault");
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    let sp = state.reg.sp_main();
    assert_eq!(
        sys.bus.sram().read32(sp + 24),
        Some(CODE_BASE),
        "{what}: stacked PC = the faulting VFP instruction"
    );
    assert!(!sys.step_one(), "{what}: vector 0 → INVSTATE in HardFault");
    assert!(sys.lockup().is_some(), "{what}: lockup");
}

/// Enable CPACR directly (skips the firmware prologue) for tests that focus
/// on a single VFP instruction's semantics rather than the enable path.
fn enable_cpacr_direct(sys: &mut Rp2350System) {
    // SCS offset 0xD88 == CPACR.
    sys.scs0.write(0xD88, CPACR_FULL);
}

fn s_reg(sys: &Rp2350System, idx: usize) -> u32 {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    state.reg.s[idx]
}

fn gpr(sys: &Rp2350System, idx: u8) -> u32 {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    state.reg.read_reg(idx)
}

fn fpscr(sys: &Rp2350System) -> u32 {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    state.reg.fpscr
}

/// Step until the PC stops advancing (reached `B .`) or a step limit / halt.
fn run_until_parked(sys: &mut Rp2350System, max_steps: usize) {
    let mut last_pc = u32::MAX;
    let mut same = 0;
    for _ in 0..max_steps {
        if !sys.step_one() {
            return; // halted
        }
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        let pc = state.reg.pc();
        if pc == last_pc {
            same += 1;
            if same >= 2 {
                return;
            }
        } else {
            same = 0;
            last_pc = pc;
        }
    }
}

// --- Tests ----------------------------------------------------------------

#[test]
fn float_add_end_to_end_with_firmware_cpacr_enable() {
    // The crisp PoC milestone: c = a + b computed by real VFP instructions,
    // with the firmware enabling CPACR itself first.
    //   a = 1.5  (0x3FC0_0000)
    //   b = 2.25 (0x4010_0000)
    //   c = 3.75 (0x4070_0000)
    let a = 1.5f32.to_bits();
    let b = 2.25f32.to_bits();
    let c = 3.75f32.to_bits();

    let mut p = Vec::new();
    enable_cpacr_via_firmware(&mut p);
    load_imm32(&mut p, 2, a);
    vmov_sn_rt(&mut p, 0, 2); // S0 = a
    load_imm32(&mut p, 3, b);
    vmov_sn_rt(&mut p, 1, 3); // S1 = b
    vadd_f32(&mut p, 2, 0, 1); // S2 = S0 + S1
    load_imm32(&mut p, 5, DATA_BASE);
    vstr(&mut p, 2, 5, 0); // [DATA_BASE] = S2
    vmov_rt_sn(&mut p, 4, 2); // R4 = S2
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    run_until_parked(&mut sys, 200);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 0), a, "S0 holds a");
    assert_eq!(s_reg(&sys, 1), b, "S1 holds b");
    assert_eq!(s_reg(&sys, 2), c, "S2 = a + b = 3.75");
    assert_eq!(gpr(&sys, 4), c, "R4 (VMOV from S2) = 3.75 bits");
    assert_eq!(
        sys.bus.sram().read32(DATA_BASE),
        Some(c),
        "VSTR wrote 3.75 to memory"
    );
}

#[test]
fn vfp_instruction_faults_when_cpacr_disabled() {
    // Default CPACR = 0 (FPU disabled). A bare VADD (no enable prologue)
    // must raise a NOCP UsageFault rather than silently nop.
    let mut p = Vec::new();
    vadd_f32(&mut p, 0, 0, 0);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    assert_nocp_delivered(&mut sys, "VFP");
}

#[test]
fn vfp_runs_after_cpacr_enabled() {
    // Same VADD, but with CPACR enabled first → it executes successfully.
    let mut p = Vec::new();
    vadd_f32(&mut p, 0, 0, 0); // 0.0 + 0.0
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    assert!(sys.step_one(), "VFP must run once CPACR is enabled");
    assert!(!sys.is_halted());
    assert_eq!(s_reg(&sys, 0), 0.0f32.to_bits());
}

#[test]
fn vmov_roundtrip_is_bit_exact() {
    // -0.0 and a payload-bearing qNaN must survive GPR -> Sn -> GPR with no
    // canonicalisation (raw u32 storage, never an f32 round-trip).
    let neg_zero = 0x8000_0000u32;
    let qnan_payload = 0x7FC0_0001u32;

    let mut p = Vec::new();
    load_imm32(&mut p, 0, neg_zero);
    vmov_sn_rt(&mut p, 4, 0); // S4 = -0.0
    vmov_rt_sn(&mut p, 1, 4); // R1 = S4
    load_imm32(&mut p, 2, qnan_payload);
    vmov_sn_rt(&mut p, 17, 2); // S17 (split-bit > 15) = qNaN
    vmov_rt_sn(&mut p, 3, 17); // R3 = S17
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 4), neg_zero, "S4 keeps -0.0 bit pattern");
    assert_eq!(gpr(&sys, 1), neg_zero, "R1 = S4 round-trip");
    assert_eq!(s_reg(&sys, 17), qnan_payload, "S17 keeps qNaN payload");
    assert_eq!(gpr(&sys, 3), qnan_payload, "R3 = S17 round-trip");
}

#[test]
fn vldr_vstr_are_bit_exact_little_endian() {
    // Place a known word in SRAM, VLDR it into S31 (top of the bank), then
    // VSTR it elsewhere. Both the register and the stored word must be exact.
    let value = 0xCAFE_F00Du32;
    let src = DATA_BASE;
    let dst = DATA_BASE + 0x40;

    let mut p = Vec::new();
    load_imm32(&mut p, 0, src);
    vldr(&mut p, 31, 0, 0); // S31 = [src]
    load_imm32(&mut p, 1, dst);
    vstr(&mut p, 31, 1, 0); // [dst] = S31
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    sys.bus.sram_mut().load(src, &value.to_le_bytes());
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 31), value, "VLDR loaded exact bits into S31");
    assert_eq!(
        sys.bus.sram().read32(dst),
        Some(value),
        "VSTR stored exact bits (little-endian)"
    );
}

#[test]
fn vldr_negative_offset() {
    // Negative immediate offset path: base = src + 8, load [base, #-8].
    let value = 0x1234_5678u32;
    let src = DATA_BASE;

    let mut p = Vec::new();
    load_imm32(&mut p, 0, src + 8);
    vldr(&mut p, 3, 0, -8); // S3 = [src+8 - 8] = [src]
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    sys.bus.sram_mut().load(src, &value.to_le_bytes());
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 3), value);
}

#[test]
fn vmrs_vmsr_fpscr_raw_roundtrip() {
    // VMSR/VMRS round-trip every implemented FPSCR bit (N Z C V, AHP, DN,
    // FZ, RMode, IDC, IXC/UFC/OFC/DZC/IOC = 0xF7C0_009F); the reserved
    // bits (QC, FZ16, LTPSIZE, Len/Stride, trap enables) are RAZ/WI.
    for (raw, want) in [
        (0xF7C0_009Fu32, 0xF7C0_009Fu32),
        (0xFFFF_FFFF, 0xF7C0_009F),
        (0x0830_9F60, 0x0000_0000),
        (0x00C0_0000, 0x00C0_0000), // RMode = RZ
    ] {
        let mut p = Vec::new();
        load_imm32(&mut p, 0, raw);
        vmsr(&mut p, 0); // FPSCR = raw
        vmrs(&mut p, 1); // R1 = FPSCR
        b_dot(&mut p);

        let mut sys = boot_program(&p);
        enable_cpacr_direct(&mut sys);
        run_until_parked(&mut sys, 100);

        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        assert_eq!(fpscr(&sys), want, "FPSCR after VMSR {raw:#010X}");
        assert_eq!(gpr(&sys, 1), want, "VMRS after VMSR {raw:#010X}");
    }
}

#[test]
fn vmov_split_bit_boundary_registers_execute() {
    // Exercise S16 and S31 at execution time (not just decode) to prove the
    // split-bit reconstruction routes to the right register slot.
    let v16 = 0xAAAA_5555u32;
    let v31 = 0x0F0F_F0F0u32;

    let mut p = Vec::new();
    load_imm32(&mut p, 0, v16);
    vmov_sn_rt(&mut p, 16, 0);
    load_imm32(&mut p, 1, v31);
    vmov_sn_rt(&mut p, 31, 1);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 16), v16);
    assert_eq!(s_reg(&sys, 31), v31);
    // Neighbours must be untouched (no aliasing into S15/S8 etc).
    assert_eq!(s_reg(&sys, 15), 0);
    assert_eq!(s_reg(&sys, 8), 0);
}

// --- F2: VSUB / VMUL / VDIV / VMOV-imm end-to-end -------------------------
//
// All operands are exactly representable f32 values whose result is also
// exact (FPSCR flags / rounding modes: see tests/vfp_fpscr.rs).

#[test]
fn vsub_f32_end_to_end_bit_exact() {
    // 3.75 - 1.5 = 2.25, all exact in f32.
    let minuend = 3.75f32.to_bits();
    let subtrahend = 1.5f32.to_bits();
    let expected = 2.25f32.to_bits();

    let mut p = Vec::new();
    load_imm32(&mut p, 0, minuend);
    vmov_sn_rt(&mut p, 0, 0); // S0 = 3.75
    load_imm32(&mut p, 1, subtrahend);
    vmov_sn_rt(&mut p, 1, 1); // S1 = 1.5
    vsub_f32(&mut p, 2, 0, 1); // S2 = S0 - S1
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 2), expected, "S2 = 3.75 - 1.5 = 2.25");
}

#[test]
fn vmul_f32_end_to_end_bit_exact() {
    // 1.5 * 2.5 = 3.75, all exact in f32.
    let a = 1.5f32.to_bits();
    let b = 2.5f32.to_bits();
    let expected = 3.75f32.to_bits();

    let mut p = Vec::new();
    load_imm32(&mut p, 0, a);
    vmov_sn_rt(&mut p, 0, 0);
    load_imm32(&mut p, 1, b);
    vmov_sn_rt(&mut p, 1, 1);
    vmul_f32(&mut p, 2, 0, 1); // S2 = S0 * S1
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 2), expected, "S2 = 1.5 * 2.5 = 3.75");
}

#[test]
fn vdiv_f32_end_to_end_bit_exact() {
    // 3.75 / 1.5 = 2.5, all exact in f32.
    let num = 3.75f32.to_bits();
    let den = 1.5f32.to_bits();
    let expected = 2.5f32.to_bits();

    let mut p = Vec::new();
    load_imm32(&mut p, 0, num);
    vmov_sn_rt(&mut p, 0, 0);
    load_imm32(&mut p, 1, den);
    vmov_sn_rt(&mut p, 1, 1);
    vdiv_f32(&mut p, 2, 0, 1); // S2 = S0 / S1
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 2), expected, "S2 = 3.75 / 1.5 = 2.5");
}

#[test]
fn vmov_immediate_loads_exact_f32() {
    // VFP modified immediates expand to exactly-representable values.
    let mut p = Vec::new();
    vmov_imm_f32(&mut p, 0, 0x00); // S0 = 2.0
    vmov_imm_f32(&mut p, 31, 0x70); // S31 = 1.0 (split-bit destination)
    vmov_imm_f32(&mut p, 4, 0x80); // S4 = -2.0 (sign bit)
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 0), 2.0f32.to_bits(), "S0 = #2.0");
    assert_eq!(s_reg(&sys, 31), 1.0f32.to_bits(), "S31 = #1.0");
    assert_eq!(s_reg(&sys, 4), (-2.0f32).to_bits(), "S4 = #-2.0");
}

#[test]
fn multi_op_float_expression_end_to_end() {
    // The F2 milestone: a multi-op expression computed entirely by real VFP
    // instructions, observed by snapshot. Compute
    //   d = (a * b) - (e / f)
    // with a=1.5, b=2.5 → a*b=3.75; e=4.5, f=1.5 → e/f=3.0; d=0.75 (exact).
    // Also store d to memory via VSTR to prove the value flows through the
    // real SystemBus. (The VMOV #imm encoder is exercised separately by
    // vmov_immediate_loads_exact_f32; here every operand is loaded via
    // load_imm32 + VMOV Sn,Rt so the focus stays on VMUL/VDIV/VSUB.)
    let a = 1.5f32.to_bits();
    let b = 2.5f32.to_bits();
    let e = 4.5f32.to_bits();
    let f = 1.5f32.to_bits();
    let expected = 0.75f32.to_bits();

    let mut p = Vec::new();
    load_imm32(&mut p, 0, a);
    vmov_sn_rt(&mut p, 0, 0); // S0 = a
    load_imm32(&mut p, 1, b);
    vmov_sn_rt(&mut p, 1, 1); // S1 = b
    load_imm32(&mut p, 2, e);
    vmov_sn_rt(&mut p, 2, 2); // S2 = e
    load_imm32(&mut p, 3, f);
    vmov_sn_rt(&mut p, 3, 3); // S3 = f
    vmul_f32(&mut p, 4, 0, 1); // S4 = a * b = 3.75
    vdiv_f32(&mut p, 5, 2, 3); // S5 = e / f = 3.0
    vsub_f32(&mut p, 6, 4, 5); // S6 = 3.75 - 3.0 = 0.75
    load_imm32(&mut p, 7, DATA_BASE);
    vstr(&mut p, 6, 7, 0); // [DATA_BASE] = S6
    vmov_rt_sn(&mut p, 8, 6); // R8 = S6
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 300);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 4), 3.75f32.to_bits(), "S4 = a*b");
    assert_eq!(s_reg(&sys, 5), 3.0f32.to_bits(), "S5 = e/f");
    assert_eq!(s_reg(&sys, 6), expected, "S6 = (a*b) - (e/f) = 0.75");
    assert_eq!(gpr(&sys, 8), expected, "R8 (VMOV from S6) = 0.75 bits");
    assert_eq!(
        sys.bus.sram().read32(DATA_BASE),
        Some(expected),
        "VSTR wrote 0.75 to memory"
    );
}

#[test]
fn vmov_to_pc_halts_instead_of_corrupting_pc() {
    // VMOV R15, S0 has Rt==15 (PC), which is UNPREDICTABLE for VMOV Sn<->Rt.
    // The emulator must halt rather than write PC (the generic CoprocStub
    // deliberately avoided PC writes; the VFP path must keep that safety).
    // CPACR is enabled so we are past coprocessor-access enforcement.
    let mut p = Vec::new();
    vmov_rt_sn(&mut p, 15, 0); // VMOV PC, S0  (Rt==15)
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(
        sys.is_halted(),
        "VMOV with Rt==15 must halt, not corrupt PC"
    );
}

// --- F3: VCMP / VCMPE.F32 → FPSCR.NZCV, VMRS APSR_nzcv, float branch ------
//
// VCMPE and VCMP set identical NZCV; they differ only in raising IOC on a
// quiet NaN (pinned in tests/vfp_fpscr.rs). (VCVT lands in F4;
// VSQRT/VABS/VNEG/VMOV-reg in the two-register copy/unary group below.)

/// Run `VCMP S0, S1` over the real system with S0=a, S1=b and return the
/// resulting FPSCR.NZCV nibble (bits[31:28]).
fn run_vcmp_nzcv(a: u32, b: u32) -> u32 {
    let mut p = Vec::new();
    load_imm32(&mut p, 0, a);
    vmov_sn_rt(&mut p, 0, 0); // S0 = a
    load_imm32(&mut p, 1, b);
    vmov_sn_rt(&mut p, 1, 1); // S1 = b
    vcmp_f32(&mut p, 0, 1);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    fpscr(&sys) >> 28
}

#[test]
fn vcmp_nzcv_less_equal_greater_unordered() {
    // ARM ARM FPCompare → FPSCR.NZCV:
    //   LT 1000 (0x8), EQ 0110 (0x6), GT 0010 (0x2), unordered 0011 (0x3).
    let one = 1.0f32.to_bits();
    let two = 2.0f32.to_bits();
    let nan = f32::NAN.to_bits();

    assert_eq!(run_vcmp_nzcv(one, two), 0b1000, "1.0 < 2.0 → N set");
    assert_eq!(run_vcmp_nzcv(two, two), 0b0110, "2.0 == 2.0 → Z,C set");
    assert_eq!(run_vcmp_nzcv(two, one), 0b0010, "2.0 > 1.0 → C set");
    assert_eq!(run_vcmp_nzcv(nan, one), 0b0011, "NaN unordered → C,V set");
    // NaN on the other operand is equally unordered.
    assert_eq!(run_vcmp_nzcv(one, nan), 0b0011, "operand-b NaN unordered");
}

#[test]
fn vcmp_negative_zero_equals_positive_zero() {
    // IEEE-754: -0.0 compares equal to +0.0 (NZCV = 0110), not less-than.
    let neg_zero = 0x8000_0000u32;
    let pos_zero = 0.0f32.to_bits();
    assert_eq!(run_vcmp_nzcv(neg_zero, pos_zero), 0b0110, "-0.0 == +0.0");
    assert_eq!(run_vcmp_nzcv(pos_zero, neg_zero), 0b0110, "+0.0 == -0.0");
}

#[test]
fn vcmp_with_zero_form_sets_nzcv() {
    // VCMP.F32 Sd, #0.0 compares Sd against +0.0 (no second register read).
    let run = |v: u32| -> u32 {
        let mut p = Vec::new();
        load_imm32(&mut p, 0, v);
        vmov_sn_rt(&mut p, 3, 0); // S3 = v
        vcmp_zero_f32(&mut p, 3); // VCMP.F32 S3, #0.0
        b_dot(&mut p);
        let mut sys = boot_program(&p);
        enable_cpacr_direct(&mut sys);
        run_until_parked(&mut sys, 100);
        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        fpscr(&sys) >> 28
    };

    assert_eq!(run((-1.0f32).to_bits()), 0b1000, "-1.0 < 0 → N");
    assert_eq!(run(0.0f32.to_bits()), 0b0110, "0.0 == 0 → Z,C");
    assert_eq!(run(1.0f32.to_bits()), 0b0010, "1.0 > 0 → C");
    assert_eq!(run(f32::NAN.to_bits()), 0b0011, "NaN unordered → C,V");
}

#[test]
fn vcmpe_matches_vcmp_nzcv() {
    // VCMPE differs from VCMP only by raising the Invalid exception (IOC)
    // on quiet NaNs; NZCV is identical, including the unordered case.
    let run_vcmpe = |a: u32, b: u32| -> u32 {
        let mut p = Vec::new();
        load_imm32(&mut p, 0, a);
        vmov_sn_rt(&mut p, 0, 0);
        load_imm32(&mut p, 1, b);
        vmov_sn_rt(&mut p, 1, 1);
        vcmpe_f32(&mut p, 0, 1);
        b_dot(&mut p);
        let mut sys = boot_program(&p);
        enable_cpacr_direct(&mut sys);
        run_until_parked(&mut sys, 100);
        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        fpscr(&sys) >> 28
    };

    let one = 1.0f32.to_bits();
    let two = 2.0f32.to_bits();
    let nan = f32::NAN.to_bits();
    assert_eq!(run_vcmpe(one, two), run_vcmp_nzcv(one, two));
    assert_eq!(run_vcmpe(two, one), run_vcmp_nzcv(two, one));
    assert_eq!(run_vcmpe(nan, one), run_vcmp_nzcv(nan, one), "unordered");
}

#[test]
fn vmrs_apsr_nzcv_transfers_fpscr_flags() {
    // VMRS APSR_nzcv, FPSCR copies FPSCR[31:28] into APSR N/Z/C/V and leaves
    // the other APSR bits (Q, GE) untouched.
    for bit in 28..=31 {
        let raw_fpscr = 1u32 << bit;
        let mut p = Vec::new();
        load_imm32(&mut p, 0, raw_fpscr);
        vmsr(&mut p, 0);
        vmrs(&mut p, 15); // VMRS APSR_nzcv, FPSCR (rt==15)
        b_dot(&mut p);

        let mut sys = boot_program(&p);
        enable_cpacr_direct(&mut sys);
        {
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!()
            };
            state.reg.apsr.q = true;
            state.reg.apsr.ge = 0x5;
        }
        run_until_parked(&mut sys, 100);

        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(state.reg.apsr.n, bit == 31, "FPSCR bit {bit}: N");
        assert_eq!(state.reg.apsr.z, bit == 30, "FPSCR bit {bit}: Z");
        assert_eq!(state.reg.apsr.c, bit == 29, "FPSCR bit {bit}: C");
        assert_eq!(state.reg.apsr.v, bit == 28, "FPSCR bit {bit}: V");
        assert!(state.reg.apsr.q, "Q flag untouched by VMRS APSR_nzcv");
        assert_eq!(state.reg.apsr.ge, 0x5, "GE field untouched");
    }
}

/// Build a `VCMP S0,S1 → VMRS APSR_nzcv → BGT` program that writes
/// `GREATER_VAL` into R4 when a > b and `LESS_VAL` otherwise, then parks.
fn vcmp_branch_bgt(a: u32, b: u32) -> Rp2350System {
    const LESS_VAL: u8 = 0x11;
    const GREATER_VAL: u8 = 0x22;

    let mut p = Vec::new();
    load_imm32(&mut p, 0, a);
    vmov_sn_rt(&mut p, 0, 0); // S0 = a
    load_imm32(&mut p, 1, b);
    vmov_sn_rt(&mut p, 1, 1); // S1 = b
    // R4 = LESS default *before* the compare: MOVS sets N/Z, so it must run
    // before VMRS installs the float-comparison flags or it would clobber them.
    movs_imm8(&mut p, 4, LESS_VAL); // R4 = LESS (default / a<=b)
    vcmp_f32(&mut p, 0, 1); // FPSCR.NZCV = compare(a, b)
    vmrs(&mut p, 15); // APSR.NZCV <- FPSCR.NZCV
    // BGT skips to the GREATER assignment. The branch sits 4 bytes before its
    // target: architectural_pc (branch_addr+4) lands exactly on L_greater, so
    // the byte offset relative to (branch_addr+4) is 0.
    bcc(&mut p, 0b1100, 0); // BGT L_greater
    b_dot(&mut p); // a<=b path parks here with R4=LESS
    movs_imm8(&mut p, 4, GREATER_VAL); // L_greater: R4 = GREATER
    b_dot(&mut p); // a>b path parks here

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 200);
    sys
}

#[test]
fn float_compare_drives_conditional_branch_bgt() {
    // The F3 milestone: a float comparison steers a real Bcc end-to-end.
    // a > b → BGT taken → R4 = GREATER; a < b → not taken → R4 = LESS.
    let sys_gt = vcmp_branch_bgt(2.0f32.to_bits(), 1.0f32.to_bits());
    assert!(!sys_gt.is_halted(), "halted: {:?}", sys_gt.halt_reason());
    assert_eq!(gpr(&sys_gt, 4), 0x22, "2.0 > 1.0: BGT taken → GREATER");

    let sys_lt = vcmp_branch_bgt(1.0f32.to_bits(), 2.0f32.to_bits());
    assert!(!sys_lt.is_halted(), "halted: {:?}", sys_lt.halt_reason());
    assert_eq!(gpr(&sys_lt, 4), 0x11, "1.0 < 2.0: BGT not taken → LESS");
}

#[test]
fn float_compare_drives_conditional_branch_blt() {
    // The mirror condition via BLT: a < b → taken, a > b → not taken. Proves
    // both branch directions are driven by the float compare, not just BGT.
    const LESS_VAL: u8 = 0x33;
    const GE_VAL: u8 = 0x44;

    let build = |a: u32, b: u32| -> Rp2350System {
        let mut p = Vec::new();
        load_imm32(&mut p, 0, a);
        vmov_sn_rt(&mut p, 0, 0);
        load_imm32(&mut p, 1, b);
        vmov_sn_rt(&mut p, 1, 1);
        // R5 = GE default before the compare (MOVS sets N/Z; see BGT helper).
        movs_imm8(&mut p, 5, GE_VAL); // R5 = GE (default / a>=b)
        vcmp_f32(&mut p, 0, 1);
        vmrs(&mut p, 15);
        bcc(&mut p, 0b1011, 0); // BLT L_less
        b_dot(&mut p); // a>=b parks here with R5=GE
        movs_imm8(&mut p, 5, LESS_VAL); // L_less: R5 = LESS
        b_dot(&mut p);
        let mut sys = boot_program(&p);
        enable_cpacr_direct(&mut sys);
        run_until_parked(&mut sys, 200);
        sys
    };

    let sys_lt = build(1.0f32.to_bits(), 2.0f32.to_bits());
    assert!(!sys_lt.is_halted(), "halted: {:?}", sys_lt.halt_reason());
    assert_eq!(gpr(&sys_lt, 5), 0x33, "1.0 < 2.0: BLT taken → LESS");

    let sys_gt = build(2.0f32.to_bits(), 1.0f32.to_bits());
    assert!(!sys_gt.is_halted(), "halted: {:?}", sys_gt.halt_reason());
    assert_eq!(gpr(&sys_gt, 5), 0x44, "2.0 > 1.0: BLT not taken → GE");
}

#[test]
fn vcmp_faults_when_cpacr_disabled() {
    // VCMP is a VFP instruction: with CPACR disabled it must raise NOCP
    // rather than silently set FPSCR.
    let mut p = Vec::new();
    vcmp_f32(&mut p, 0, 1);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    assert_nocp_delivered(&mut sys, "VCMP");
}

// --- F4: VCVT integer ↔ float conversion (final FPU PoC step) -------------
//
// All conversions execute on the real system. The to-integer forms use
// round-toward-zero with saturation and NaN→0; the to-float forms round per
// FPSCR.RMode (RN here). Flags and the other modes: tests/vfp_fpscr.rs.
// (VABS/VNEG/VSQRT/VMOV-reg are implemented in the section that follows.)

/// Load `src_bits` into S0, run one VCVT (encoded by `emit`) writing S1, and
/// return the raw bits of S1.
fn run_vcvt(src_bits: u32, emit: impl Fn(&mut Vec<u16>, u8, u8)) -> u32 {
    let mut p = Vec::new();
    load_imm32(&mut p, 0, src_bits);
    vmov_sn_rt(&mut p, 0, 0); // S0 = src
    emit(&mut p, 1, 0); // S1 = VCVT(S0)
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    s_reg(&sys, 1)
}

#[test]
fn vcvt_f32_to_s32_truncates_and_saturates() {
    // Round-toward-zero (not nearest): 2.9 → 2, -2.9 → -2.
    assert_eq!(
        run_vcvt(2.9f32.to_bits(), vcvt_s32_f32),
        2i32 as u32,
        "2.9 → 2"
    );
    assert_eq!(
        run_vcvt((-2.9f32).to_bits(), vcvt_s32_f32),
        (-2i32) as u32,
        "-2.9 → -2 (toward zero)"
    );
    // Saturation: out-of-range floats clamp to i32::MAX / i32::MIN.
    assert_eq!(
        run_vcvt(3e9f32.to_bits(), vcvt_s32_f32),
        i32::MAX as u32,
        "3e9 saturates to i32::MAX"
    );
    assert_eq!(
        run_vcvt((-3e9f32).to_bits(), vcvt_s32_f32),
        i32::MIN as u32,
        "-3e9 saturates to i32::MIN"
    );
    // NaN converts to 0.
    assert_eq!(run_vcvt(f32::NAN.to_bits(), vcvt_s32_f32), 0, "NaN → 0");
}

#[test]
fn vcvt_f32_to_u32_truncates_and_saturates() {
    assert_eq!(run_vcvt(2.9f32.to_bits(), vcvt_u32_f32), 2, "2.9 → 2");
    assert_eq!(
        run_vcvt(5e9f32.to_bits(), vcvt_u32_f32),
        u32::MAX,
        "5e9 saturates to u32::MAX"
    );
    // Negative floats clamp to 0 for an unsigned destination.
    assert_eq!(run_vcvt((-1.5f32).to_bits(), vcvt_u32_f32), 0, "-1.5 → 0");
    assert_eq!(run_vcvt(f32::NAN.to_bits(), vcvt_u32_f32), 0, "NaN → 0");
}

#[test]
fn vcvt_s32_to_f32_is_exact_for_small_integers() {
    // 42 and -7 are exactly representable, so the result is bit-exact.
    assert_eq!(
        run_vcvt(42u32, vcvt_f32_s32),
        42.0f32.to_bits(),
        "42 → 42.0"
    );
    assert_eq!(
        run_vcvt((-7i32) as u32, vcvt_f32_s32),
        (-7.0f32).to_bits(),
        "-7 → -7.0"
    );
}

#[test]
fn vcvt_u32_to_f32_rounds_to_nearest() {
    // 0xFFFFFFFF is not exactly representable in f32; it rounds to nearest
    // (4294967295.0 → 4294967296.0 == 2^32), matching `u32 as f32`. Signed
    // interpretation of the same bits would (wrongly) give -1.0, so this also
    // proves the unsigned source path.
    assert_eq!(
        run_vcvt(0xFFFF_FFFF, vcvt_f32_u32),
        (u32::MAX as f32).to_bits(),
        "0xFFFFFFFF → 4294967296.0 (round-to-nearest)"
    );
    assert_eq!(
        run_vcvt(0xFFFF_FFFF, vcvt_f32_u32),
        4294967295.0f32.to_bits(),
        "literal 4294967295.0 rounds to the same f32"
    );
}

#[test]
fn vcvt_int_float_int_round_trip() {
    // The F4 milestone: 42 → 42.0 → 42, computed entirely by real VCVT
    // instructions on the system bus.
    //   S0 = 42 (int), S1 = VCVT.F32.S32 S0 = 42.0, S2 = VCVT.S32.F32 S1 = 42.
    let mut p = Vec::new();
    movs_imm8(&mut p, 0, 42);
    vmov_sn_rt(&mut p, 0, 0); // S0 = 42 (integer bit pattern)
    vcvt_f32_s32(&mut p, 1, 0); // S1 = (f32) 42
    vcvt_s32_f32(&mut p, 2, 1); // S2 = (i32) 42.0
    vmov_rt_sn(&mut p, 1, 2); // R1 = S2
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 0), 42, "S0 holds integer 42");
    assert_eq!(s_reg(&sys, 1), 42.0f32.to_bits(), "S1 = (f32) 42 = 42.0");
    assert_eq!(s_reg(&sys, 2), 42, "S2 = (i32) 42.0 = 42 (round-trip)");
    assert_eq!(gpr(&sys, 1), 42, "R1 (VMOV from S2) = 42");
}

#[test]
fn vcvt_float_arith_then_to_int() {
    // A float computation whose result is observed as an integer: with
    // a=1.5, b=2.5 → a*b=3.75, VCVT.S32.F32 truncates 3.75 → 3.
    let mut p = Vec::new();
    load_imm32(&mut p, 0, 1.5f32.to_bits());
    vmov_sn_rt(&mut p, 0, 0); // S0 = 1.5
    load_imm32(&mut p, 1, 2.5f32.to_bits());
    vmov_sn_rt(&mut p, 1, 1); // S1 = 2.5
    vmul_f32(&mut p, 2, 0, 1); // S2 = 3.75
    vcvt_s32_f32(&mut p, 3, 2); // S3 = (i32) 3.75 = 3
    vmov_rt_sn(&mut p, 2, 3); // R2 = S3
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 2), 3.75f32.to_bits(), "S2 = 1.5 * 2.5 = 3.75");
    assert_eq!(s_reg(&sys, 3), 3, "S3 = (i32) 3.75 = 3 (toward zero)");
    assert_eq!(gpr(&sys, 2), 3, "R2 = 3");
}

#[test]
fn vcvt_faults_when_cpacr_disabled() {
    // VCVT is a VFP instruction: with CPACR disabled it must raise NOCP
    // rather than silently no-op.
    let mut p = Vec::new();
    vcvt_s32_f32(&mut p, 0, 0);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    assert_nocp_delivered(&mut sys, "VCVT");
}

// --- VMOV-reg / VABS / VNEG / VSQRT.F32 (two-register copy/unary group) ---
//
// VMOV-reg/VABS/VNEG are BIT-EXACT: the emulator implements VABS as a sign
// clear (& 0x7FFFFFFF) and VNEG as a sign flip (^ 0x80000000) — pure bit ops,
// NOT f32::abs/neg — so NaN payloads and -0.0 survive verbatim (proven below).
// VSQRT rounds per FPSCR.RMode (RN here); a negative operand yields the
// default NaN with IOC (tests/vfp_fpscr.rs).

/// Load `src_bits` into S0, run one unary op (encoded by `emit`) writing S1,
/// and return the raw bits of S1.
fn run_unary(src_bits: u32, emit: impl Fn(&mut Vec<u16>, u8, u8)) -> u32 {
    let mut p = Vec::new();
    load_imm32(&mut p, 0, src_bits);
    vmov_sn_rt(&mut p, 0, 0); // S0 = src (raw bits, no f32 round-trip)
    emit(&mut p, 1, 0); // S1 = op(S0)
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    s_reg(&sys, 1)
}

#[test]
fn vabs_is_bit_exact_sign_clear() {
    // -3.5 → 3.5 (numeric), and the sign bit is cleared regardless of payload.
    assert_eq!(
        run_unary((-3.5f32).to_bits(), vabs_f32),
        3.5f32.to_bits(),
        "VABS(-3.5) = 3.5"
    );
    assert_eq!(
        run_unary(3.5f32.to_bits(), vabs_f32),
        3.5f32.to_bits(),
        "VABS(3.5) = 3.5 (already positive)"
    );
    // -0.0 → +0.0 (sign bit cleared).
    assert_eq!(
        run_unary(0x8000_0000, vabs_f32),
        0x0000_0000,
        "VABS(-0.0) = +0.0"
    );
    // A signed NaN with a payload: only the sign bit changes, payload preserved
    // (f32::abs would be allowed to canonicalise — the bit op must not).
    let neg_nan_payload = 0xFFC0_1234u32;
    assert_eq!(
        run_unary(neg_nan_payload, vabs_f32),
        0x7FC0_1234,
        "VABS clears only the sign bit of a payload NaN"
    );
}

#[test]
fn vneg_is_bit_exact_sign_flip() {
    // 1.5 → -1.5 and back.
    assert_eq!(
        run_unary(1.5f32.to_bits(), vneg_f32),
        (-1.5f32).to_bits(),
        "VNEG(1.5) = -1.5"
    );
    assert_eq!(
        run_unary((-1.5f32).to_bits(), vneg_f32),
        1.5f32.to_bits(),
        "VNEG(-1.5) = 1.5"
    );
    // +0.0 → -0.0 (sign bit toggled, not canonicalised away).
    assert_eq!(
        run_unary(0x0000_0000, vneg_f32),
        0x8000_0000,
        "VNEG(+0.0) = -0.0"
    );
    // NaN payload preserved, only the sign bit flips.
    let qnan_payload = 0x7FC0_00ABu32;
    assert_eq!(
        run_unary(qnan_payload, vneg_f32),
        0xFFC0_00AB,
        "VNEG flips only the sign bit of a payload NaN"
    );
}

#[test]
fn vmov_register_copy_is_bit_exact() {
    // VMOV.F32 Sd, Sm is a raw register copy: -0.0 and a payload NaN survive.
    assert_eq!(
        run_unary(0x8000_0000, vmov_reg_f32),
        0x8000_0000,
        "VMOV-reg keeps -0.0"
    );
    assert_eq!(
        run_unary(0x7F80_0001, vmov_reg_f32),
        0x7F80_0001,
        "VMOV-reg keeps an sNaN payload verbatim"
    );
    assert_eq!(
        run_unary(0xDEAD_BEEF, vmov_reg_f32),
        0xDEAD_BEEF,
        "VMOV-reg copies arbitrary bits"
    );
}

#[test]
fn vsqrt_computes_square_root() {
    // Exactly-representable results are bit-exact under round-to-nearest.
    assert_eq!(
        run_unary(4.0f32.to_bits(), vsqrt_f32),
        2.0f32.to_bits(),
        "VSQRT(4.0) = 2.0"
    );
    assert_eq!(
        run_unary(2.0f32.to_bits(), vsqrt_f32),
        2.0f32.sqrt().to_bits(),
        "VSQRT(2.0) = 1.41421... (matches f32::sqrt round-to-nearest)"
    );
    // A negative operand yields the default NaN (IOC: tests/vfp_fpscr.rs).
    let r = run_unary((-4.0f32).to_bits(), vsqrt_f32);
    assert!(
        f32::from_bits(r).is_nan(),
        "VSQRT(-4.0) is NaN, got {:#010X}",
        r
    );
}

#[test]
fn vsqrt_vabs_compose_end_to_end() {
    // The milestone: VSQRT(VABS(-4.0)) = 2.0, computed entirely by real VFP
    // instructions and observed off the live S register file / memory.
    //   S0 = -4.0; S1 = VABS S0 = 4.0; S2 = VSQRT S1 = 2.0; [DATA_BASE] = S2.
    let mut p = Vec::new();
    load_imm32(&mut p, 0, (-4.0f32).to_bits());
    vmov_sn_rt(&mut p, 0, 0); // S0 = -4.0
    vabs_f32(&mut p, 1, 0); // S1 = |S0| = 4.0
    vsqrt_f32(&mut p, 2, 1); // S2 = sqrt(S1) = 2.0
    vneg_f32(&mut p, 3, 2); // S3 = -S2 = -2.0
    load_imm32(&mut p, 5, DATA_BASE);
    vstr(&mut p, 2, 5, 0); // [DATA_BASE] = S2
    vmov_rt_sn(&mut p, 4, 2); // R4 = S2
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 200);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 1), 4.0f32.to_bits(), "S1 = |−4.0| = 4.0");
    assert_eq!(s_reg(&sys, 2), 2.0f32.to_bits(), "S2 = sqrt(4.0) = 2.0");
    assert_eq!(s_reg(&sys, 3), (-2.0f32).to_bits(), "S3 = -S2 = -2.0");
    assert_eq!(
        gpr(&sys, 4),
        2.0f32.to_bits(),
        "R4 (VMOV from S2) = 2.0 bits"
    );
    assert_eq!(
        sys.bus.sram().read32(DATA_BASE),
        Some(2.0f32.to_bits()),
        "VSTR wrote 2.0 to memory"
    );
}

#[test]
fn vsqrt_split_bit_registers_execute() {
    // Exercise S16/S31 at execution time so the split-bit reconstruction is
    // proven for the unary group, not just decode.
    let mut p = Vec::new();
    load_imm32(&mut p, 0, 9.0f32.to_bits());
    vmov_sn_rt(&mut p, 16, 0); // S16 = 9.0
    vsqrt_f32(&mut p, 31, 16); // S31 = sqrt(S16) = 3.0
    vabs_f32(&mut p, 30, 31); // S30 = |S31| = 3.0
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 31), 3.0f32.to_bits(), "S31 = sqrt(9.0) = 3.0");
    assert_eq!(s_reg(&sys, 30), 3.0f32.to_bits(), "S30 = |S31| = 3.0");
}

#[test]
fn vsqrt_faults_when_cpacr_disabled() {
    // VSQRT is a VFP instruction: with CPACR disabled it must raise
    // NoCoprocessor rather than silently no-op (proves the new unary arms are
    // gated like the rest of the VFP subset).
    let mut p = Vec::new();
    vsqrt_f32(&mut p, 0, 0);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    assert_nocp_delivered(&mut sys, "VSQRT");
}

// --- FPU FP context stacking across an exception (R-4) --------------------

/// End-to-end proof of FPU exception safety: a Thread that is using the FP
/// unit (CONTROL.FPCA set by a VFP instruction) takes a TIMER0 IRQ; the
/// handler clobbers S0-S15/FPSCR *and* S16-S31 with its own VFP work, then
/// `BX LR`. After the return the caller-visible FP context (S0-S15 + FPSCR)
/// must be exactly what it was before the interrupt — the extended (FType=0)
/// exception frame preserved (lazily, at the handler's first FP
/// instruction) and unstacked them. S16-S31 are callee-saved and are NOT
/// stacked, so they keep the handler's clobbered values.
#[test]
fn fp_context_preserved_across_timer_irq() {
    const HANDLER_BASE: u32 = 0x2000_1000;
    const VTOR_BASE: u32 = 0x2000_2000;
    const S_CLOBBER: u32 = 0xC0DE_C0DE;
    const ORIG_FPSCR: u32 = 0x8000_0000; // FPSCR.N set — a recognisable value
    const FPSCR_CLOBBER: u32 = 0x1000_0000;

    // Thread program: enable CPACR, touch the FP unit (sets CONTROL.FPCA so
    // the next exception entry stacks the extended frame), then park in `B .`.
    // The first FP instruction opens a new FP context (FPSCR = FPDSCR), so
    // the sentinel FPSCR is written by the thread after it.
    let mut thread = Vec::new();
    enable_cpacr_via_firmware(&mut thread);
    vmov_reg_f32(&mut thread, 0, 0); // VMOV S0, S0 — no-op value-wise, sets FPCA
    load_imm32(&mut thread, 1, ORIG_FPSCR);
    vmsr(&mut thread, 1); // FPSCR = sentinel
    b_dot(&mut thread);

    // Handler: clobber a representative span of the FP register file plus
    // FPSCR, clear the TIMER0 IRQ source (INTR W1C + INTF), then BX LR.
    let mut handler = Vec::new();
    load_imm32(&mut handler, 0, S_CLOBBER);
    for &sn in &[0u8, 1, 15, 16, 17, 31] {
        vmov_sn_rt(&mut handler, sn, 0);
    }
    load_imm32(&mut handler, 1, FPSCR_CLOBBER);
    vmsr(&mut handler, 1); // FPSCR = clobber
    load_imm32(&mut handler, 0, 0x400B_003C); // TIMER0 INTR
    movs_imm8(&mut handler, 1, 1);
    str_rt_rn0(&mut handler, 1, 0); // W1C alarm0
    load_imm32(&mut handler, 0, 0x400B_0044); // TIMER0 INTF
    movs_imm8(&mut handler, 1, 0);
    str_rt_rn0(&mut handler, 1, 0);
    handler.push(0x4770); // BX LR (EXC_RETURN)

    let mut sys = boot_program(&thread);
    sys.bus
        .sram_mut()
        .load(HANDLER_BASE, &halfwords_to_bytes(&handler));
    // Vector table: TIMER0_IRQ_0 = IRQ0 = exception 16 → offset 0x40.
    let handler_vec: u32 = HANDLER_BASE | 1; // Thumb bit
    sys.bus
        .sram_mut()
        .load(VTOR_BASE + 0x40, &handler_vec.to_le_bytes());
    sys.scs0.write(0xD08, VTOR_BASE); // VTOR
    sys.nvic0.write_reg(0x100, 1); // NVIC ISER0 — enable IRQ0

    // Seed the caller's FP register file + FPSCR with distinct sentinels.
    {
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        for (i, s) in state.reg.s.iter_mut().enumerate() {
            *s = 0xA000_0000 + i as u32;
        }
    }

    // Arm TIMER0 alarm0 for 1 us so the IRQ fires while the thread is parked.
    sys.periph.timer0.write(Tick(0), 0x040, 0x01); // INTE.alarm0
    sys.periph.timer0.write(Tick(0), 0x010, 1); // ALARM0 target

    // Step until we observe a full Thread → Handler → Thread round trip.
    let mut entered_handler = false;
    let mut returned = false;
    for _ in 0..600 {
        assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        match state.reg.mode() {
            mimop_rp2350::cpu::state::ExecMode::Handler => entered_handler = true,
            mimop_rp2350::cpu::state::ExecMode::Thread if entered_handler => {
                returned = true;
                break;
            }
            _ => {}
        }
    }
    assert!(entered_handler, "TIMER0 IRQ never entered the handler");
    assert!(returned, "handler never returned to Thread mode");

    // S0-S15 and FPSCR must be exactly the pre-interrupt values: the extended
    // frame round-tripped them across the handler's clobbering.
    for i in 0..16 {
        assert_eq!(
            s_reg(&sys, i),
            0xA000_0000 + i as u32,
            "S{i} must be restored across the IRQ"
        );
    }
    assert_eq!(
        fpscr(&sys),
        ORIG_FPSCR,
        "FPSCR must be restored across the IRQ"
    );

    // S16-S31 are callee-saved (never stacked): the ones the handler wrote keep
    // the clobber value; the untouched ones keep their original sentinel.
    assert_eq!(
        s_reg(&sys, 16),
        S_CLOBBER,
        "S16 is NOT restored (callee-saved)"
    );
    assert_eq!(
        s_reg(&sys, 17),
        S_CLOBBER,
        "S17 is NOT restored (callee-saved)"
    );
    assert_eq!(
        s_reg(&sys, 31),
        S_CLOBBER,
        "S31 is NOT restored (callee-saved)"
    );
    assert_eq!(
        s_reg(&sys, 20),
        0xA000_0000 + 20,
        "S20 untouched by handler stays at its sentinel"
    );

    // FPCA must be active again after the extended-frame return.
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    assert_ne!(
        state.reg.control() & 0x04,
        0,
        "CONTROL.FPCA re-activated on extended-frame return"
    );
}

// --- F5: three-register multiply-accumulate group end-to-end --------------
//
// Inputs are picked so the algebra is exact in f32 (small integers fit
// without rounding), which makes the non-fused arms (VMLA/VMLS/VNMUL/
// VNMLA/VNMLS) bit-exact against the closed-form expectation. The fused
// family (VFMA/VFMS/VFNMA/VFNMS) is checked against `f32::mul_add` on the
// host — Rust's `mul_add` matches the ARM `FPMulAdd` contract (single
// rounding), so it is a valid oracle. A dedicated test below pins one
// (a,b,c) triple where the fused and non-fused results actually differ,
// to prove the implementation is NOT silently the same on both paths.

/// Three-operand VFP test boilerplate: enable CPACR, load three f32 bit
/// patterns into S0/S1/S2 (Sd/Sn/Sm), then return the program prefix.
/// Caller appends the instruction-under-test and `b_dot` and runs.
fn three_arg_prologue(sd_bits: u32, sn_bits: u32, sm_bits: u32) -> Vec<u16> {
    let mut p = Vec::new();
    load_imm32(&mut p, 0, sd_bits);
    vmov_sn_rt(&mut p, 0, 0); // S0 = Sd seed
    load_imm32(&mut p, 1, sn_bits);
    vmov_sn_rt(&mut p, 1, 1); // S1 = Sn
    load_imm32(&mut p, 2, sm_bits);
    vmov_sn_rt(&mut p, 2, 2); // S2 = Sm
    p
}

#[test]
fn vmla_f32_end_to_end_non_fused() {
    // 2.0 + (3.0 * 4.0) = 14.0. All operands and result exact in f32.
    let mut p = three_arg_prologue(2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits());
    vmla_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 0), 14.0f32.to_bits(), "S0 = Sd + Sn*Sm");
}

#[test]
fn vmls_f32_end_to_end_non_fused() {
    // 14.0 - (3.0 * 4.0) = 2.0.
    let mut p = three_arg_prologue(14.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits());
    vmls_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 0), 2.0f32.to_bits(), "S0 = Sd - Sn*Sm");
}

#[test]
fn vnmul_f32_end_to_end_non_fused() {
    // -(3.0 * 4.0) = -12.0. Sd is overwritten, not read, so its seed does not
    // affect the result — pin it anyway to a sentinel to catch a stray read.
    let mut p = three_arg_prologue(0xDEAD_BEEFu32, 3.0f32.to_bits(), 4.0f32.to_bits());
    vnmul_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 0), (-12.0f32).to_bits(), "S0 = -(Sn*Sm)");
}

#[test]
fn vnmla_f32_end_to_end_non_fused() {
    // -2.0 - (3.0 * 4.0) = -14.0.  (== -(Sd + Sn*Sm))
    let mut p = three_arg_prologue(2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits());
    vnmla_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 0), (-14.0f32).to_bits(), "S0 = -Sd - Sn*Sm");
}

#[test]
fn vnmls_f32_end_to_end_non_fused() {
    // -2.0 + (3.0 * 4.0) = 10.0.
    let mut p = three_arg_prologue(2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits());
    vnmls_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 0), 10.0f32.to_bits(), "S0 = -Sd + Sn*Sm");
}

#[test]
fn vfma_f32_end_to_end_fused() {
    // Easy small-integer case (also exact under non-fused). Real fused-vs-
    // non-fused divergence is pinned in `fused_vs_nonfused_results_differ`.
    let mut p = three_arg_prologue(2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits());
    vfma_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    let expected = 3.0f32.mul_add(4.0, 2.0).to_bits();
    assert_eq!(s_reg(&sys, 0), expected, "S0 = mul_add(Sn, Sm, Sd)");
    assert_eq!(expected, 14.0f32.to_bits());
}

#[test]
fn vfms_f32_end_to_end_fused() {
    // mul_add(-Sn, Sm, Sd) = 2 + (-3)*4 = -10.
    let mut p = three_arg_prologue(2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits());
    vfms_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    let expected = (-3.0f32).mul_add(4.0, 2.0).to_bits();
    assert_eq!(s_reg(&sys, 0), expected, "S0 = mul_add(-Sn, Sm, Sd)");
    assert_eq!(expected, (-10.0f32).to_bits());
}

#[test]
fn vfnma_f32_end_to_end_fused() {
    // mul_add(-Sn, Sm, -Sd) = -2 + (-3)*4 = -14.
    let mut p = three_arg_prologue(2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits());
    vfnma_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    let expected = (-3.0f32).mul_add(4.0, -2.0).to_bits();
    assert_eq!(s_reg(&sys, 0), expected, "S0 = mul_add(-Sn, Sm, -Sd)");
    assert_eq!(expected, (-14.0f32).to_bits());
}

#[test]
fn vfnms_f32_end_to_end_fused() {
    // mul_add(Sn, Sm, -Sd) = -2 + 3*4 = 10.
    let mut p = three_arg_prologue(2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits());
    vfnms_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    let expected = 3.0f32.mul_add(4.0, -2.0).to_bits();
    assert_eq!(s_reg(&sys, 0), expected, "S0 = mul_add(Sn, Sm, -Sd)");
    assert_eq!(expected, 10.0f32.to_bits());
}

/// The whole point of having a separate fused family: a real input triple
/// where VFMA and VMLA produce DIFFERENT bit patterns. If this test ever
/// regresses to "equal", the VFMA arm has silently collapsed to the
/// non-fused path (e.g. someone wrote `a*b + c` instead of `mul_add`).
///
/// Construction: a = 1 + 2^-23 (smallest f32 > 1), b = a, c = -(1 + 2^-22).
///   Exact a*b   = 1 + 2^-22 + 2^-46.
///   f32 a*b rounds to 1 + 2^-22 (ulp at 1 is 2^-23; 2^-46 is far below
///                                 half-ulp, so it rounds down).
///   Non-fused (a*b)+c = (1+2^-22) + (-(1+2^-22)) = +0.0.
///   Fused mul_add(a,b,c) = (1+2^-22+2^-46) - (1+2^-22) = 2^-46 ≠ 0.
/// Same construction is reusable for VFMS/VFNMA/VFNMS by toggling signs;
/// the principle is identical, so one pinned triple suffices.
#[test]
fn vfma_vs_vmla_results_differ_proof_of_fused() {
    let a_bits: u32 = 0x3F80_0001; // 1.0 + 2^-23
    let b_bits: u32 = 0x3F80_0001;
    let c_bits: u32 = 0xBF80_0002; // -(1.0 + 2^-22)
    let a = f32::from_bits(a_bits);
    let b = f32::from_bits(b_bits);
    let c = f32::from_bits(c_bits);

    // Host-side sanity: the two paths *must* differ on this input. If they
    // do not (e.g. an exotic Rust target with an aggressive fma rewrite),
    // the proof is meaningless and the test should fail loudly.
    let host_nonfused_bits = (a * b + c).to_bits();
    let host_fused_bits = a.mul_add(b, c).to_bits();
    assert_ne!(
        host_nonfused_bits, host_fused_bits,
        "test input no longer distinguishes fused from non-fused on this host"
    );
    // Pin the expected values so a host that quietly changes f32 rounding
    // would surface here, not silently re-pass.
    assert_eq!(host_nonfused_bits, 0x0000_0000, "non-fused = +0.0");
    assert_eq!(host_fused_bits, 0x2880_0000, "fused = 2^-46");

    // Run VMLA on the emulator: should match host non-fused.
    let mut p = three_arg_prologue(c_bits, a_bits, b_bits);
    vmla_f32(&mut p, 0, 1, 2); // S0 = c + a*b (non-fused)
    b_dot(&mut p);
    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(
        s_reg(&sys, 0),
        host_nonfused_bits,
        "VMLA must match non-fused (a*b + c)"
    );

    // Run VFMA with the same inputs: must match host fused — different bits.
    let mut p = three_arg_prologue(c_bits, a_bits, b_bits);
    vfma_f32(&mut p, 0, 1, 2); // S0 = mul_add(a, b, c)
    b_dot(&mut p);
    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(
        s_reg(&sys, 0),
        host_fused_bits,
        "VFMA must match fused mul_add(a, b, c) — distinct from VMLA above"
    );

    // Closing cross-check: emulator-VFMA and emulator-VMLA truly differ.
    assert_ne!(host_fused_bits, host_nonfused_bits);
}

/// Companion regression to `vfma_vs_vmla_results_differ_proof_of_fused`: cover
/// the other three fused/non-fused pairs (VFMS↔VMLS, VFNMA↔VNMLA, VFNMS↔VNMLS)
/// on inputs where the two paths bit-exactly differ, so that silently
/// rewriting any of the fused arms back to `(sn*sm)±sd` is caught immediately.
///
/// Each pair needs the c that makes `c ± a*b` cancel near zero (otherwise the
/// fused/non-fused difference vanishes in the higher-magnitude operand). With
/// a=b=1+2^-23 (so a*b = 1+2^-22 non-fused):
///   - VMLA  / VFMA : Sd + Sn*Sm cancels when c = -(1+2^-22)
///   - VMLS  / VFMS : Sd - Sn*Sm cancels when c = +(1+2^-22)
///   - VNMLA / VFNMA: -Sd - Sn*Sm cancels when c = -(1+2^-22)
///   - VNMLS / VFNMS: -Sd + Sn*Sm cancels when c = +(1+2^-22)
#[test]
fn fused_variants_each_differ_from_their_non_fused_sibling() {
    let a_bits: u32 = 0x3F80_0001; // 1.0 + 2^-23
    let b_bits: u32 = 0x3F80_0001;
    let c_neg_bits: u32 = 0xBF80_0002; // -(1.0 + 2^-22)
    let c_pos_bits: u32 = 0x3F80_0002; // +(1.0 + 2^-22)
    let a = f32::from_bits(a_bits);
    let b = f32::from_bits(b_bits);
    let c_neg = f32::from_bits(c_neg_bits);
    let c_pos = f32::from_bits(c_pos_bits);

    // Helper: run a single instruction with (Sd, S1, S2) = (init_sd, a, b),
    // returning post Sd bits.
    let run = |init_sd: u32, encode: &dyn Fn(&mut Vec<u16>)| -> u32 {
        let mut p = three_arg_prologue(init_sd, a_bits, b_bits);
        encode(&mut p);
        b_dot(&mut p);
        let mut sys = boot_program(&p);
        enable_cpacr_direct(&mut sys);
        run_until_parked(&mut sys, 100);
        assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
        s_reg(&sys, 0)
    };

    // --- VMLS (c=+, cancels) / VFMS: Sd = Sd - Sn*Sm vs fma(-Sn, Sm, Sd).
    let vmls = run(c_pos_bits, &|p| vmls_f32(p, 0, 1, 2));
    let vfms = run(c_pos_bits, &|p| vfms_f32(p, 0, 1, 2));
    assert_eq!(vmls, (c_pos - a * b).to_bits(), "VMLS = c - a*b non-fused");
    assert_eq!(
        vfms,
        (-a).mul_add(b, c_pos).to_bits(),
        "VFMS = fma(-a, b, c)"
    );
    assert_ne!(vmls, vfms, "VFMS must NOT silently match VMLS");

    // --- VNMLA (c=-, cancels) / VFNMA. ARM ARM VNMLA is
    // FPAdd(FPNeg(D), FPNeg(N*M)): the negations apply to the operands, so a
    // cancelling sum is an exact zero whose sign follows the rounding mode
    // (+0.0 in RN), not -(+0.0).
    let vnmla = run(c_neg_bits, &|p| vnmla_f32(p, 0, 1, 2));
    let vfnma = run(c_neg_bits, &|p| vfnma_f32(p, 0, 1, 2));
    assert_eq!(
        vnmla,
        ((-c_neg) + (-(a * b))).to_bits(),
        "VNMLA = (-c) + (-(a*b)) non-fused"
    );
    assert_eq!(vnmla, 0, "cancelling VNMLA is +0.0 in RN");
    assert_eq!(
        vfnma,
        (-a).mul_add(b, -c_neg).to_bits(),
        "VFNMA = fma(-a, b, -c)"
    );
    assert_ne!(vnmla, vfnma, "VFNMA must NOT silently match VNMLA");

    // --- VNMLS (c=+, cancels) / VFNMS: ARM ARM VNMLS is
    // FPAdd(FPNeg(D), N*M), so the cancelling sum is +0.0 in RN.
    let vnmls = run(c_pos_bits, &|p| vnmls_f32(p, 0, 1, 2));
    let vfnms = run(c_pos_bits, &|p| vfnms_f32(p, 0, 1, 2));
    assert_eq!(
        vnmls,
        ((-c_pos) + a * b).to_bits(),
        "VNMLS = (-c) + a*b non-fused"
    );
    assert_eq!(vnmls, 0, "cancelling VNMLS is +0.0 in RN");
    assert_eq!(
        vfnms,
        a.mul_add(b, -c_pos).to_bits(),
        "VFNMS = fma(a, b, -c)"
    );
    assert_ne!(vnmls, vfnms, "VFNMS must NOT silently match VNMLS");
}

#[test]
fn vfp_three_reg_arith_high_split_registers_execute() {
    // Exercise Sd=31, Sn=30, Sm=29 to prove the split-bit reconstruction in
    // the decoder routes correctly all the way through execute.
    // VMLA: S31 = S31 + S30*S29 with S31=2, S30=3, S29=4 → 14.
    let mut p = Vec::new();
    load_imm32(&mut p, 0, 2.0f32.to_bits());
    vmov_sn_rt(&mut p, 31, 0);
    load_imm32(&mut p, 1, 3.0f32.to_bits());
    vmov_sn_rt(&mut p, 30, 1);
    load_imm32(&mut p, 2, 4.0f32.to_bits());
    vmov_sn_rt(&mut p, 29, 2);
    vmla_f32(&mut p, 31, 30, 29);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    enable_cpacr_direct(&mut sys);
    run_until_parked(&mut sys, 100);

    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(s_reg(&sys, 31), 14.0f32.to_bits());
    // Neighbours must be untouched (no aliasing into the low half).
    assert_eq!(s_reg(&sys, 15), 0);
    assert_eq!(s_reg(&sys, 0), 0, "S0 must not alias S31/S30/S29");
}

#[test]
fn vfma_disabled_without_cpacr_faults_like_vadd() {
    // The new fused arm must obey the same CPACR gate as VADD: bare VFMA
    // without enabling the FPU raises NOCP, never silently
    // no-ops. Mirrors `vfp_instruction_faults_when_cpacr_disabled`.
    let mut p = Vec::new();
    vfma_f32(&mut p, 0, 1, 2);
    b_dot(&mut p);

    let mut sys = boot_program(&p);
    assert_nocp_delivered(&mut sys, "VFMA");
}
