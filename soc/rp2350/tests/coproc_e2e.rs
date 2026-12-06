//! Phase R-4 coproc Step 0 — end-to-end CPACR gating of the non-FP
//! coprocessor instructions (MCR/MRC/MCRR/MRRC/CDP) on the full
//! `Rp2350System`.
//!
//! The firmware itself programs CPACR through the real `SystemBus` → `Scs`
//! path (MMIO `STR` to 0xE000_ED88), so the tests cover the SCS field
//! retention (CP0/4/5/7/10/11 retained, unassigned fields RAZ/WI) together
//! with the executor's access check (0b00 deny / 0b01 privileged /
//! 0b11 full, CONTROL.nPRIV).
//!
//! Every instruction halfword below was produced by
//! `arm-none-eabi-as -mcpu=cortex-m33 -mfpu=fpv5-sp-d16 -mthumb` from the
//! mnemonic in the adjacent comment (no hand-assembled words). CP0 is the
//! GPIO coprocessor since Step 1 (see tests/gpioc_e2e.rs): `mrc p0, ..., c8`
//! samples GPIO_IN, which is 0 here because no pad input is driven.
//!
//! A denied access is a NOCP UsageFault (fault step F1). UsageFault is
//! disabled at reset (SHCSR.USGFAULTENA = 0), so it escalates to HardFault:
//! the harness installs a vector table whose HardFault handler is a `B .`
//! and the tests assert CFSR.NOCP, HFSR.FORCED and the stacked PC of the
//! faulting instruction.

use essiun_rp2350::scs::{cfsr, hfsr};
use essiun_rp2350::system::{CpuCore, Rp2350System};

const CODE_BASE: u32 = 0x2000_0000;
const STACK_TOP: u32 = 0x2008_0000;
/// Vector table + HardFault handler (`B .`) placed away from the code.
const VTOR: u32 = 0x2001_0000;
const HARDFAULT_HANDLER: u32 = 0x2001_0100;

// movw r0, #0xED88 ; movt r0, #0xE000  → r0 = &CPACR
const R0_EQ_CPACR: [u16; 4] = [0xF64E, 0x5088, 0xF2CE, 0x0000];
const MOVS_R1_3: [u16; 1] = [0x2103]; // movs r1, #3 (CP0 = 0b11)
const MOVS_R1_1: [u16; 1] = [0x2101]; // movs r1, #1 (CP0 = 0b01)
const MOV_R1_ONES: [u16; 2] = [0xF04F, 0x31FF]; // mov.w r1, #0xFFFFFFFF
const MOV_R1_FPU_PRIV: [u16; 2] = [0xF44F, 0x01A0]; // mov.w r1, #0x00500000
const MOV_R1_CP10_FULL: [u16; 2] = [0xF44F, 0x1140]; // mov.w r1, #0x00300000
const MOV_R1_CP11_FULL: [u16; 2] = [0xF44F, 0x0140]; // mov.w r1, #0x00C00000
const MOV_R1_CP10_PRIV_CP11_FULL: [u16; 2] = [0xF44F, 0x0150]; // mov.w r1, #0x00D00000
const STR_R1_R0: [u16; 1] = [0x6001]; // str r1, [r0, #0]
// movs r2, #1 ; msr CONTROL, r2 ; isb  → Thread mode, nPRIV = 1
const DROP_PRIVILEGE: [u16; 5] = [0x2201, 0xF382, 0x8814, 0xF3BF, 0x8F6F];
const MRC_P0_R3: [u16; 2] = [0xEE10, 0x3018]; // mrc p0, #0, r3, c0, c8
const MRC_P1_R3: [u16; 2] = [0xEE10, 0x3110]; // mrc p1, #0, r3, c0, c0
const MCRR_P0_R1_R2: [u16; 2] = [0xEC42, 0x1040]; // mcrr p0, #4, r1, r2, c0
const VADD_S0: [u16; 2] = [0xEE30, 0x0A00]; // vadd.f32 s0, s0, s0
const VMOV_S0_ONE: [u16; 2] = [0xEEB7, 0x0A00]; // vmov.f32 s0, #1.0
const VMOV_R3_S0: [u16; 2] = [0xEE10, 0x3A10]; // vmov r3, s0
const B_DOT: [u16; 1] = [0xE7FE]; // b .

fn program(parts: &[&[u16]]) -> Vec<u16> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

fn boot(hws: &[u16]) -> Rp2350System {
    let bytes: Vec<u8> = hws.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(CODE_BASE, &bytes);
    sys.bus
        .sram_mut()
        .load(VTOR + 12, &(HARDFAULT_HANDLER | 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(HARDFAULT_HANDLER, &B_DOT[0].to_le_bytes());
    sys.scs0.write(0xD08, VTOR);
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM");
    };
    state.reg.set_pc(CODE_BASE);
    state.reg.set_sp_main(STACK_TOP);
    state.reg.r[3] = 0xDEAD_BEEF;
    sys
}

fn pc(sys: &Rp2350System) -> u32 {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    state.reg.pc()
}

fn r3(sys: &Rp2350System) -> u32 {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    state.reg.r[3]
}

/// Step until `B .` is reached (PC == `park`), the system halts, or the
/// step budget runs out.
fn run_to(sys: &mut Rp2350System, park: u32) {
    for _ in 0..100 {
        if pc(sys) == park || !sys.step_one() {
            return;
        }
    }
}

fn park_addr(hws: &[u16]) -> u32 {
    CODE_BASE + (hws.len() as u32 - 1) * 2
}

/// Stacked return address of the exception frame on MSP (basic frame).
fn stacked_pc(sys: &Rp2350System) -> u32 {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    sys.bus.sram().read32(state.reg.sp_main() + 24).unwrap()
}

/// The NOCP UsageFault was delivered: escalated to the HardFault handler
/// (UsageFault disabled at reset) with CFSR.NOCP and HFSR.FORCED latched.
fn assert_nocp(sys: &Rp2350System) {
    assert!(
        !sys.is_halted(),
        "NOCP must be delivered, got halt: {:?}",
        sys.halt_reason()
    );
    assert_eq!(sys.scs0.cfsr(), cfsr::NOCP, "CFSR.NOCP");
    assert_eq!(sys.scs0.hfsr(), hfsr::FORCED, "escalated to HardFault");
    assert_eq!(sys.scs0.vectactive(), 3, "in the HardFault handler");
    assert_eq!(pc(sys), HARDFAULT_HANDLER);
}

#[test]
fn cp0_access_runs_after_firmware_enables_cpacr() {
    let p = program(&[
        &R0_EQ_CPACR,
        &MOVS_R1_3,
        &STR_R1_R0,
        &MRC_P0_R3,
        &MCRR_P0_R1_R2,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(pc(&sys), park_addr(&p));
    assert_eq!(sys.scs0.cpacr(), 0b11, "CP0 field retained by the SCS");
    assert_eq!(r3(&sys), 0, "GPIOC lo_in_get: no pad input driven");
}

#[test]
fn cp0_access_faults_with_cpacr_at_reset() {
    let p = program(&[&MRC_P0_R3, &B_DOT]);
    let mut sys = boot(&p);
    assert!(sys.step_one(), "MRC p0 with CPACR = 0 faults (NOCP)");
    assert_nocp(&sys);
    assert_eq!(stacked_pc(&sys), CODE_BASE, "stacked PC = the MRC");
    assert_eq!(r3(&sys), 0xDEAD_BEEF, "faulting MRC must not write Rt");
}

#[test]
fn unassigned_coprocessor_stays_denied_with_all_ones_cpacr() {
    // CP1 has no coprocessor on RP2350: its CPACR field is RAZ/WI, so even
    // an all-ones CPACR write leaves it denied — while CP0 opens.
    let p = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_ONES,
        &STR_R1_R0,
        &MRC_P0_R3,
        &MRC_P1_R3,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert_nocp(&sys);
    assert_eq!(sys.scs0.cpacr(), 0x00F0_CF03);
    assert_eq!(r3(&sys), 0, "the CP0 MRC before the CP1 one ran");
    assert_eq!(stacked_pc(&sys), CODE_BASE + 18, "faulted on the CP1 MRC");
}

#[test]
fn privileged_only_cp0_runs_privileged_and_faults_after_npriv() {
    // CP0 = 0b01: allowed in privileged Thread mode ...
    let p = program(&[&R0_EQ_CPACR, &MOVS_R1_1, &STR_R1_R0, &MRC_P0_R3, &B_DOT]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(r3(&sys), 0);

    // ... and NOCP once the firmware drops to unprivileged (nPRIV = 1).
    let p = program(&[
        &R0_EQ_CPACR,
        &MOVS_R1_1,
        &STR_R1_R0,
        &DROP_PRIVILEGE,
        &MRC_P0_R3,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert_nocp(&sys);
    assert_eq!(r3(&sys), 0xDEAD_BEEF);
}

#[test]
fn privileged_only_fpu_follows_npriv() {
    // CP10/CP11 = 0b01 (0x00500000): the VFP gate now honours
    // privileged-only access instead of treating it as disabled.
    let p = program(&[&R0_EQ_CPACR, &MOV_R1_FPU_PRIV, &STR_R1_R0, &VADD_S0, &B_DOT]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());

    let p = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_FPU_PRIV,
        &STR_R1_R0,
        &DROP_PRIVILEGE,
        &VADD_S0,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert_nocp(&sys);
}

// ARMv8-M decides FP access on CPACR.CP10 alone; CP11 must be programmed
// to the same value but is not consulted (ARMv8-M ARM, CPACR). The
// firmware below sets the fields independently to pin that.

#[test]
fn fpu_runs_with_only_cp10_enabled() {
    // CPACR = CP10 full, CP11 = 0b00: 1.0 + 1.0 = 2.0 (0x4000_0000).
    let p = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP10_FULL,
        &STR_R1_R0,
        &VMOV_S0_ONE,
        &VADD_S0,
        &VMOV_R3_S0,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert_eq!(sys.scs0.cpacr(), 0x0030_0000, "CP10 retained, CP11 clear");
    assert_eq!(r3(&sys), 2.0f32.to_bits());
}

#[test]
fn fpu_is_denied_with_only_cp11_enabled() {
    let p = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP11_FULL,
        &STR_R1_R0,
        &VADD_S0,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert_nocp(&sys);
}

#[test]
fn fpu_privilege_follows_cp10_not_cp11() {
    // CP10 = 0b01 (privileged only), CP11 = 0b11 (full): unprivileged
    // Thread mode is denied because CP10 decides.
    let p = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP10_PRIV_CP11_FULL,
        &STR_R1_R0,
        &VADD_S0,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());

    let p = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP10_PRIV_CP11_FULL,
        &STR_R1_R0,
        &DROP_PRIVILEGE,
        &VADD_S0,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert_nocp(&sys);
}

// The T = 1 ARMv8 FP data-processing ops (here VMINNM) are FP
// instructions, so the CPACR.CP10 gate applies to them too.
// Encoding from arm-none-eabi-as -mcpu=cortex-m33 -mfpu=fpv5-sp-d16.
const VMINNM_S0_S1_S2: [u16; 2] = [0xFE80, 0x0AC1];

#[test]
fn t1_fp_data_processing_faults_with_fpu_disabled() {
    let p = program(&[&VMINNM_S0_S1_S2, &B_DOT]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert_nocp(&sys);
}

#[test]
fn t1_fp_data_processing_runs_with_fpu_enabled() {
    let p = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP10_FULL,
        &STR_R1_R0,
        &VMINNM_S0_S1_S2,
        &B_DOT,
    ]);
    let mut sys = boot(&p);
    run_to(&mut sys, park_addr(&p));
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
}
