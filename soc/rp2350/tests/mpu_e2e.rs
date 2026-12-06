//! Cortex-M33 MPU (PMSAv8, single bank) on the full `Rp2350System`.
//!
//! Hand-assembled streams (always run) pin the fault delivery of every
//! access class the MPU decorator sees: data loads / stores (DACCVIOL +
//! MMFAR), multi-word LDM / STM atomicity, instruction fetch (IACCVIOL,
//! including the second halfword of a Thumb-32 instruction), LDRT / STRT
//! (unprivileged whatever the context), unprivileged MPU register access
//! (precise BusFault), exception stacking (MSTKERR), unstacking
//! (MUNSTKERR), lazy FP state preservation (MLSPERR), exclusives (the
//! global monitor is not touched by a denied access), vector-table reads
//! (never checked) and MPU_CTRL.HFNMIENA.
//!
//! `mpu.s` (built at test time, skipped without the arm-none-eabi
//! toolchain) is pico-sdk-style firmware: MPU disable → MAIR / regions
//! through RNR and the RBAR_An / RLAR_An aliases → enable with barriers,
//! an unprivileged task on PSP, per-task region switching, XN SRAM and
//! LDRT / STRT from privileged code.

use essiun_rp2350::cpu::CpuState;
use essiun_rp2350::cpu::state::ExecMode;
use essiun_rp2350::mpu::{Mpu, ctrl, reg};
use essiun_rp2350::scs::{cfsr, fpccr, hfsr, shcsr};
use essiun_rp2350::sysexc::FaultCause;
use essiun_rp2350::system::{CpuCore, Rp2350System};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const CODE: u32 = 0x2000_0000;
const HANDLER: u32 = 0x2000_0400;
/// A second handler (SysTick in the lazy FP test).
const HANDLER2: u32 = 0x2000_0500;
const VTOR: u32 = 0x2000_0800;
/// Region 1: unprivileged task RAM (RW any, XN).
const TASK: u32 = 0x2002_0000;
const TASK_END: u32 = 0x2002_0400;
/// Region 2: the main stack (RW privileged-only, XN).
const KSTACK_BASE: u32 = 0x2003_F000;
const KSTACK: u32 = 0x2004_0000;
/// Covered by no region.
const NO_REGION: u32 = 0x2003_0000;
const MPU_CTRL: u32 = 0xE000_ED94;

const FAULTS_ENA: u32 = shcsr::MEMFAULTENA | shcsr::BUSFAULTENA | shcsr::USGFAULTENA;

fn arm(sys: &Rp2350System) -> &CpuState {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn arm_mut(sys: &mut Rp2350System) -> &mut CpuState {
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn mem(sys: &Rp2350System, addr: u32) -> u32 {
    sys.bus.sram().read32(addr).expect("SRAM address")
}

fn load_halfwords(sys: &mut Rp2350System, addr: u32, code: &[u16]) {
    let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
    sys.bus.sram_mut().load(addr, &bytes);
}

fn region(sys: &mut Rp2350System, n: u32, base: u32, limit: u32, ap: u32, xn: bool, en: bool) {
    sys.mpu0.write(reg::RNR, n);
    sys.mpu0.write(reg::RBAR, base | (ap << 1) | xn as u32);
    sys.mpu0.write(reg::RLAR, (limit & !0x1F) | en as u32);
}

/// Thread-mode privileged core at `CODE` running `code`, every vector at
/// a `bx lr` handler, fault handlers enabled, and the MPU on with
/// PRIVDEFENA: region 0 = code + vectors (RO any, executable), region 1 =
/// task RAM (RW any, XN), region 2 = main stack (RW privileged, XN).
fn boot(code: &[u16]) -> Rp2350System {
    let mut sys = Rp2350System::new();
    load_halfwords(&mut sys, CODE, code);
    load_halfwords(&mut sys, HANDLER, &[0x4770]); // bx lr
    for n in 2..=47u32 {
        sys.bus
            .sram_mut()
            .load(VTOR + 4 * n, &(HANDLER | 1).to_le_bytes());
    }
    sys.scs0.write(0xD08, VTOR);
    sys.scs0.write(0xD24, FAULTS_ENA);
    let state = arm_mut(&mut sys);
    state.reg.set_pc(CODE);
    state.reg.set_sp_main(KSTACK);
    state.reg.set_lr(0xDEAD_BEEF);
    sys.mpu0.write(reg::MAIR0, 0x44); // attr 0 = Normal non-cacheable
    region(&mut sys, 0, CODE, CODE + 0xFFF, 0b11, false, true);
    region(&mut sys, 1, TASK, TASK_END - 1, 0b01, true, true);
    region(&mut sys, 2, KSTACK_BASE, KSTACK - 1, 0b00, true, true);
    sys.mpu0.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
    sys
}

/// Unprivileged Thread mode on the PSP at the top of the task RAM.
fn unprivileged(sys: &mut Rp2350System) {
    let state = arm_mut(sys);
    state.reg.set_control(0b11); // nPRIV | SPSEL
    state.reg.set_sp_process(TASK_END);
}

fn step(sys: &mut Rp2350System) {
    assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
}

fn assert_memmanage(sys: &Rp2350System, cfsr_bits: u32) {
    assert_eq!(sys.scs0.vectactive(), 4, "MemManage entered");
    assert_eq!(sys.scs0.cfsr(), cfsr_bits);
}

// ----- data accesses -------------------------------------------------

#[test]
fn unprivileged_load_without_a_region_is_daccviol_with_mmfar() {
    // ldr r0, [r1]
    let mut sys = boot(&[0x6808]);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.r[1] = NO_REGION;
    arm_mut(&mut sys).reg.r[0] = 0x1234;
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), NO_REGION);
    let psp = arm(&sys).reg.sp_process();
    assert_eq!(mem(&sys, psp), 0x1234, "r0 not loaded (stacked R0)");
    assert_eq!(mem(&sys, psp + 24), CODE, "stacked PC = the load");
}

#[test]
fn privileged_load_without_a_region_uses_privdefena() {
    let mut sys = boot(&[0x6808]);
    arm_mut(&mut sys).reg.r[1] = NO_REGION;
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 0);
    assert_eq!(arm(&sys).reg.pc(), CODE + 2);

    // Without PRIVDEFENA a privileged no-hit access faults too.
    let mut sys = boot(&[0x6808]);
    sys.mpu0.write(reg::CTRL, ctrl::ENABLE);
    arm_mut(&mut sys).reg.r[1] = NO_REGION;
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
}

#[test]
fn unprivileged_store_to_a_read_only_region_writes_nothing() {
    // str r0, [r1]
    let mut sys = boot(&[0x6008]);
    unprivileged(&mut sys);
    let target = CODE + 0x100;
    arm_mut(&mut sys).reg.r[1] = target;
    arm_mut(&mut sys).reg.r[0] = 0xAAAA_5555;
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), target);
    assert_eq!(mem(&sys, target), 0);
}

#[test]
fn memmanage_disabled_escalates_to_hardfault_with_mmfar() {
    let mut sys = boot(&[0x6808]);
    sys.scs0.write(0xD24, 0);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.r[1] = NO_REGION;
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 3);
    assert_eq!(sys.scs0.hfsr(), hfsr::FORCED);
    assert_eq!(sys.scs0.cfsr(), cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), NO_REGION);
}

#[test]
fn ldm_with_a_denied_second_word_loads_nothing() {
    // ldm r1!, {r2, r3}
    let mut sys = boot(&[0xC90C]);
    unprivileged(&mut sys);
    sys.bus
        .sram_mut()
        .load(TASK_END - 4, &0x1111_1111u32.to_le_bytes());
    let state = arm_mut(&mut sys);
    state.reg.r[1] = TASK_END - 4;
    state.reg.r[2] = 2;
    state.reg.r[3] = 3;
    state.reg.set_sp_process(TASK_END - 0x100);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), TASK_END, "the first denied word");
    let psp = arm(&sys).reg.sp_process();
    // Stacked R0-R3: r1 not written back, r2 / r3 not loaded.
    assert_eq!(mem(&sys, psp + 4), TASK_END - 4);
    assert_eq!(mem(&sys, psp + 8), 2);
    assert_eq!(mem(&sys, psp + 12), 3);
}

#[test]
fn stm_with_a_denied_word_stores_nothing() {
    // stm r1!, {r2, r3}
    let mut sys = boot(&[0xC10C]);
    unprivileged(&mut sys);
    let state = arm_mut(&mut sys);
    state.reg.r[1] = TASK_END - 4;
    state.reg.r[2] = 0x2222_2222;
    state.reg.r[3] = 0x3333_3333;
    state.reg.set_sp_process(TASK_END - 0x100);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), TASK_END);
    assert_eq!(mem(&sys, TASK_END - 4), 0, "first word not stored either");
}

#[test]
fn overlapping_regions_fault_even_for_privileged_code() {
    let mut sys = boot(&[0x6808]);
    // Region 3 overlaps the task RAM.
    region(&mut sys, 3, TASK + 0x200, TASK + 0x2FF, 0b01, true, true);
    arm_mut(&mut sys).reg.r[1] = TASK + 0x200;
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), TASK + 0x200);
}

// ----- instruction fetch ---------------------------------------------

#[test]
fn fetch_from_an_xn_region_is_iaccviol_without_mmfar() {
    let mut sys = boot(&[]);
    load_halfwords(&mut sys, TASK, &[0xBF00]); // nop in task RAM (XN)
    arm_mut(&mut sys).reg.set_pc(TASK);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::IACCVIOL);
    assert_eq!(sys.scs0.mmfar(), 0);
    assert_eq!(mem(&sys, KSTACK - 32 + 24), TASK, "stacked PC");
}

#[test]
fn second_halfword_of_a_thumb32_fetch_is_checked() {
    // A Thumb-32 `nop.w` straddling the end of the executable region 0;
    // the unprivileged thread has no region for its second halfword.
    let mut sys = boot(&[]);
    let at = CODE + 0xFFE;
    load_halfwords(&mut sys, at, &[0xF3AF, 0x8000]);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.set_pc(at);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::IACCVIOL);
    assert_eq!(mem(&sys, TASK_END - 32 + 24), at, "stacked PC = the insn");
}

#[test]
fn second_halfword_in_a_readable_xn_region_is_iaccviol() {
    // As above, but the second halfword is readable (RO any) and only
    // execute-never: the fetch must apply the execute check, not a read.
    let mut sys = boot(&[]);
    region(&mut sys, 3, CODE + 0x1000, CODE + 0x10FF, 0b11, true, true);
    let at = CODE + 0xFFE;
    load_halfwords(&mut sys, at, &[0xF3AF, 0x8000]);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.set_pc(at);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::IACCVIOL);
    assert_eq!(mem(&sys, TASK_END - 32 + 24), at, "stacked PC = the insn");
}

/// Privileged code outside every region (PRIVDEFENA default map: SRAM is
/// executable) that a later region turns execute-never.
const LOOP: u32 = 0x2001_0000;

#[test]
fn already_executed_code_made_xn_is_iaccviol() {
    // nop ; b LOOP — run (and decode-cache) both, then region 3 makes the
    // loop XN: the next fetch must fault, a cached decode notwithstanding.
    let mut sys = boot(&[]);
    load_halfwords(&mut sys, LOOP, &[0xBF00, 0xE7FD]);
    arm_mut(&mut sys).reg.set_pc(LOOP);
    for _ in 0..4 {
        step(&mut sys);
    }
    assert_eq!(arm(&sys).reg.pc(), LOOP);
    region(&mut sys, 3, LOOP, LOOP + 0xFF, 0b01, true, true);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::IACCVIOL);
    assert_eq!(mem(&sys, KSTACK - 32 + 24), LOOP, "stacked PC");
}

#[test]
fn already_executed_thumb32_whose_second_halfword_becomes_xn_is_iaccviol() {
    // nop.w straddling LOOP + 0x1000 ; b back. After it has run, region 3
    // makes only the second halfword execute-never.
    let mut sys = boot(&[]);
    let at = LOOP + 0xFFE;
    load_halfwords(&mut sys, at, &[0xF3AF, 0x8000, 0xE7FC]);
    arm_mut(&mut sys).reg.set_pc(at);
    for _ in 0..4 {
        step(&mut sys);
    }
    assert_eq!(arm(&sys).reg.pc(), at);
    region(&mut sys, 3, LOOP + 0x1000, LOOP + 0x10FF, 0b01, true, true);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::IACCVIOL);
    assert_eq!(mem(&sys, KSTACK - 32 + 24), at, "stacked PC = the insn");
}

#[test]
fn unaligned_load_straddling_into_a_denied_granule_reports_its_first_byte() {
    // ldr r0, [r1] at the last two bytes of the task RAM: the second half
    // lies in no region. MMFAR is the first denied byte (the region end).
    let mut sys = boot(&[0x6808]);
    unprivileged(&mut sys);
    let state = arm_mut(&mut sys);
    state.reg.r[1] = TASK_END - 2;
    state.reg.set_sp_process(TASK_END - 0x100);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), TASK_END);
}

#[test]
fn unaligned_store_straddling_into_a_denied_granule_writes_nothing() {
    // str r0, [r1]
    let mut sys = boot(&[0x6008]);
    unprivileged(&mut sys);
    let state = arm_mut(&mut sys);
    state.reg.r[0] = 0xA1B2_C3D4;
    state.reg.r[1] = TASK_END - 2;
    state.reg.set_sp_process(TASK_END - 0x100);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), TASK_END);
    assert_eq!(mem(&sys, TASK_END - 4), 0, "allowed half not stored");
    assert_eq!(mem(&sys, TASK_END), 0, "denied half not stored");
}

#[test]
fn disabling_the_mpu_makes_sram_executable_again() {
    let mut sys = boot(&[]);
    load_halfwords(&mut sys, TASK, &[0xBF00]);
    sys.mpu0.write(reg::CTRL, 0);
    arm_mut(&mut sys).reg.set_pc(TASK);
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 0);
    assert_eq!(arm(&sys).reg.pc(), TASK + 2);
}

// ----- LDRT / STRT ---------------------------------------------------

#[test]
fn ldrt_from_privileged_code_is_checked_as_unprivileged() {
    // ldr.w r0, [r1, #4]; ldrt r0, [r1, #4]
    let mut sys = boot(&[0xF8D1, 0x0004, 0xF851, 0x0E04]);
    sys.bus
        .sram_mut()
        .load(NO_REGION + 4, &0xCAFE_F00Du32.to_le_bytes());
    arm_mut(&mut sys).reg.r[1] = NO_REGION;
    step(&mut sys);
    assert_eq!(arm(&sys).reg.r[0], 0xCAFE_F00D, "privileged LDR.W");
    arm_mut(&mut sys).reg.r[0] = 0;
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), NO_REGION + 4);
    assert_eq!(mem(&sys, KSTACK - 32 + 24), CODE + 4, "stacked PC = LDRT");
}

#[test]
fn strt_family_in_handler_mode_is_unprivileged() {
    // strt r0, [r1, #4]; strbt r0, [r2]; ldrsht r3, [r1, #4]
    let mut sys = boot(&[0xF841, 0x0E04, 0xF802, 0x0E00, 0xF931, 0x3E04]);
    let state = arm_mut(&mut sys);
    state.reg.set_mode(ExecMode::Handler);
    state.reg.exception_number = 15;
    state.reg.r[0] = 0x0000_8001;
    state.reg.r[1] = TASK;
    state.reg.r[2] = KSTACK_BASE; // privileged-only region
    step(&mut sys);
    assert_eq!(mem(&sys, TASK + 4), 0x8001, "STRT to RW-any region");
    step(&mut sys);
    assert_eq!(sys.scs0.cfsr(), cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), KSTACK_BASE);
    assert_eq!(mem(&sys, KSTACK_BASE), 0);
}

#[test]
fn ldrsht_loads_through_the_unprivileged_path() {
    // ldrsht r3, [r1, #4]
    let mut sys = boot(&[0xF931, 0x3E04]);
    sys.bus.sram_mut().load(TASK + 4, &0x8001u32.to_le_bytes());
    arm_mut(&mut sys).reg.r[1] = TASK;
    step(&mut sys);
    assert_eq!(arm(&sys).reg.r[3], 0xFFFF_8001);
}

// ----- MPU registers -------------------------------------------------

#[test]
fn unprivileged_mpu_register_write_is_a_precise_busfault() {
    // str r0, [r1]
    let mut sys = boot(&[0x6008]);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.r[1] = MPU_CTRL;
    arm_mut(&mut sys).reg.r[0] = 0;
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 5, "BusFault");
    assert_eq!(sys.scs0.cfsr(), cfsr::PRECISERR | cfsr::BFARVALID);
    assert_eq!(sys.scs0.bfar(), MPU_CTRL);
    assert_eq!(sys.mpu0.read(reg::CTRL), ctrl::ENABLE | ctrl::PRIVDEFENA);
}

#[test]
fn privileged_mpu_register_writes_are_per_core() {
    // str r0, [r1]
    let mut sys = boot(&[0x6008]);
    arm_mut(&mut sys).reg.r[1] = MPU_CTRL;
    arm_mut(&mut sys).reg.r[0] = ctrl::ENABLE | ctrl::HFNMIENA | ctrl::PRIVDEFENA;
    step(&mut sys);
    assert_eq!(sys.mpu0.read(reg::CTRL), 0b111);
    assert_eq!(sys.mpu1.read(reg::CTRL), 0, "core 1 has its own MPU");
}

// ----- exception entry / return / lazy FP ----------------------------

#[test]
fn denied_exception_stacking_is_mstkerr_and_writes_nothing() {
    let mut sys = boot(&[0xBF00, 0xBF00]);
    unprivileged(&mut sys);
    // The 32-byte frame would straddle the bottom of the task RAM.
    arm_mut(&mut sys).reg.set_sp_process(TASK + 0x10);
    sys.bus.sram_mut().load(TASK, &[0xEE; 16]);
    sys.scs0.set_pendst(true);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::MSTKERR);
    assert_eq!(sys.scs0.mmfar(), 0, "no MMFAR for stacking");
    assert!(sys.scs0.pendst_set(), "SysTick left pending");
    for i in 0..4 {
        assert_eq!(mem(&sys, TASK + 4 * i), 0xEEEE_EEEE, "frame word {i}");
    }
}

/// A guard region (privileged-only) just below an unprivileged task's
/// stack (the task RAM). A Thread PUSH running into it is a data access
/// violation with MMFAR; an exception whose frame would run into it is
/// MSTKERR without MMFAR.
#[test]
fn stack_guard_push_is_daccviol_and_stacking_is_mstkerr() {
    const GUARD: u32 = TASK - 0x20;
    // push.w {r0-r12, lr}: 56 bytes from PSP = TASK + 0x20.
    let mut sys = boot(&[0xE92D, 0x5FFF]);
    region(&mut sys, 3, GUARD, TASK - 1, 0b00, true, true);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.set_sp_process(TASK + 0x20);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), TASK + 0x20 - 56, "lowest pushed word");
    // The fault's own 32-byte frame fits above the guard.
    assert_eq!(arm(&sys).reg.sp_process(), TASK);
    assert_eq!(mem(&sys, TASK + 24), CODE, "stacked PC = the PUSH");
    for a in (GUARD..TASK).step_by(4) {
        assert_eq!(mem(&sys, a), 0, "guard word {a:#x}");
    }

    // An interrupt taken at a PSP whose frame reaches into the guard.
    let mut sys = boot(&[0xBF00, 0xBF00]);
    region(&mut sys, 3, GUARD, TASK - 1, 0b00, true, true);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.set_sp_process(TASK + 0x10);
    sys.scs0.set_pendst(true);
    step(&mut sys);
    assert_memmanage(&sys, cfsr::MSTKERR);
    assert_eq!(sys.scs0.mmfar(), 0, "no MMFAR for stacking");
    assert!(sys.scs0.pendst_set(), "SysTick left pending");
    for a in (GUARD..TASK + 0x10).step_by(4) {
        assert_eq!(mem(&sys, a), 0, "no frame word at {a:#x}");
    }
}

/// HFNMIENA = 0: a HardFault handler returning to an unprivileged Thread
/// unstacks at the Thread's (positive) priority, so the MPU applies.
#[test]
fn unstacking_from_hardfault_is_checked_at_the_returned_to_priority() {
    // ldr r0, [r1] (denied, MemManage disabled → HardFault)
    let mut sys = boot(&[0x6808]);
    sys.scs0.write(0xD24, 0);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.r[1] = NO_REGION;
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 3, "HardFault");
    // The PSP frame becomes privileged-only before the handler returns.
    region(&mut sys, 1, TASK, TASK_END - 1, 0b00, true, true);
    step(&mut sys); // bx lr
    assert_ne!(sys.scs0.cfsr() & cfsr::MUNSTKERR, 0, "MUNSTKERR");
    assert_eq!(sys.scs0.vectactive(), 3, "tail-chained into HardFault");
    assert_eq!(arm(&sys).reg.mode(), ExecMode::Handler);
}

#[test]
fn denied_exception_return_is_munstkerr() {
    let mut sys = boot(&[0xBF00, 0xBF00, 0xBF00]);
    unprivileged(&mut sys);
    sys.scs0.set_pendst(true);
    step(&mut sys); // nop, then SysTick stacks on the PSP
    assert_eq!(sys.scs0.vectactive(), 15);
    // The task RAM becomes privileged-only before the handler returns.
    region(&mut sys, 1, TASK, TASK_END - 1, 0b00, true, true);
    step(&mut sys); // bx lr -> unstacking (unprivileged) denied
    assert_memmanage(&sys, cfsr::MUNSTKERR);
    assert_eq!(
        arm(&sys).reg.lr(),
        0xFFFF_FFFD,
        "tail-chained, same EXC_RETURN"
    );
    assert_eq!(sys.scs0.mmfar(), 0);
}

#[test]
fn exception_return_to_privileged_thread_unstacks_with_privilege() {
    let mut sys = boot(&[0xBF00, 0xBF00, 0xBF00]);
    let state = arm_mut(&mut sys);
    state.reg.set_control(0b10); // privileged, PSP
    state.reg.set_sp_process(TASK_END);
    sys.scs0.set_pendst(true);
    step(&mut sys);
    region(&mut sys, 1, TASK, TASK_END - 1, 0b00, true, true);
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 0, "returned");
    assert_eq!(sys.scs0.cfsr(), 0);
    assert_eq!(arm(&sys).reg.pc(), CODE + 2);
}

#[test]
fn vector_table_reads_are_never_checked() {
    let mut sys = boot(&[0xBF00, 0xBF00]);
    // Move the vector table outside every region, PRIVDEFENA off.
    const VT2: u32 = 0x2001_0000;
    for n in 2..=47u32 {
        sys.bus
            .sram_mut()
            .load(VT2 + 4 * n, &(HANDLER | 1).to_le_bytes());
    }
    sys.scs0.write(0xD08, VT2);
    sys.mpu0.write(reg::CTRL, ctrl::ENABLE);
    unprivileged(&mut sys);
    sys.scs0.set_pendst(true);
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 15, "SysTick entered");
    assert_eq!(sys.scs0.cfsr(), 0);
}

#[test]
fn denied_lazy_fp_save_is_mlsperr() {
    // Thread: vmov.f32 s0, #1.0 (opens the FP context); nop
    // SysTick handler: vmov.f32 s1, #1.0 (triggers the lazy save)
    let mut sys = boot(&[0xEEB7, 0x0A00, 0xBF00, 0xBF00]);
    load_halfwords(&mut sys, HANDLER2, &[0xEEF7, 0x0A00, 0x4770]);
    sys.bus
        .sram_mut()
        .load(VTOR + 4 * 15, &(HANDLER2 | 1).to_le_bytes());
    sys.scs0.write(0xD88, 0xF << 20); // CPACR CP10/CP11 full access
    sys.scs0.write(0xD20, 0xF000_0000); // SysTick priority 0xF0
    unprivileged(&mut sys);
    step(&mut sys); // FP context opened, CONTROL.FPCA = 1
    assert_ne!(arm(&sys).reg.control() & 0b100, 0, "FPCA");
    sys.scs0.set_pendst(true);
    step(&mut sys); // nop, SysTick entry reserves the FP area on the PSP
    assert_eq!(sys.scs0.vectactive(), 15);
    let fpccr_v = sys.scs0.fpccr();
    assert_ne!(fpccr_v & fpccr::LSPACT, 0);
    assert_ne!(fpccr_v & fpccr::USER, 0, "unprivileged owner");
    assert_ne!(fpccr_v & fpccr::MMRDY, 0);
    // The FP area becomes privileged-only: the unprivileged save is denied.
    region(&mut sys, 1, TASK, TASK_END - 1, 0b00, true, true);
    step(&mut sys);
    assert_eq!(sys.scs0.cfsr(), cfsr::MLSPERR);
    assert_eq!(sys.scs0.mmfar(), 0);
    assert_eq!(sys.scs0.vectactive(), 4, "MemManage preempts SysTick");
    assert_eq!(arm(&sys).reg.s[1], 0, "FP instruction did not retire");
}

/// Unprivileged Thread opens an FP context (FPCA) and SysTick reserves
/// its lazy FP area on the PSP with `shcsr` enabled; the area is then made
/// privileged-only. SysTick's handler runs `handler`.
fn lazy_fp_owned_by_unprivileged_thread(shcsr: u32, handler: &[u16]) -> Rp2350System {
    // Thread: vmov.f32 s0, #1.0 (opens the FP context); nop
    let mut sys = boot(&[0xEEB7, 0x0A00, 0xBF00, 0xBF00]);
    load_halfwords(&mut sys, HANDLER2, handler);
    sys.bus
        .sram_mut()
        .load(VTOR + 4 * 15, &(HANDLER2 | 1).to_le_bytes());
    sys.scs0.write(0xD24, shcsr);
    sys.scs0.write(0xD88, 0xF << 20); // CPACR CP10/CP11 full access
    sys.scs0.write(0xD20, 0xF000_0000); // SysTick priority 0xF0
    unprivileged(&mut sys);
    step(&mut sys);
    sys.scs0.set_pendst(true);
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 15);
    assert_ne!(sys.scs0.fpccr() & fpccr::LSPACT, 0);
    assert_ne!(sys.scs0.fpccr() & fpccr::HFRDY, 0, "owner at priority >= 0");
    region(&mut sys, 1, TASK, TASK_END - 1, 0b00, true, true);
    sys
}

#[test]
fn mlsperr_with_memmanage_not_ready_escalates_to_hardfault() {
    // SysTick handler: vmov.f32 s1, #1.0; bx lr
    let mut sys = lazy_fp_owned_by_unprivileged_thread(
        shcsr::BUSFAULTENA | shcsr::USGFAULTENA,
        &[0xEEF7, 0x0A00, 0x4770],
    );
    let f = sys.scs0.fpccr();
    assert_eq!(f & fpccr::MMRDY, 0, "MemManage was disabled at entry");
    assert_ne!(f & (fpccr::BFRDY | fpccr::UFRDY), 0);
    step(&mut sys);
    assert_eq!(sys.scs0.cfsr(), cfsr::MLSPERR);
    assert_eq!(sys.scs0.hfsr(), hfsr::FORCED);
    assert_eq!(sys.scs0.vectactive(), 3, "HardFault preempts SysTick");
}

/// The lazy save is checked at the owner's recorded priority
/// (FPCCR.HFRDY), not the executing handler's: a SysTick handler that
/// raised its priority with `cpsid f` still gets MLSPERR with
/// HFNMIENA = 0 (MemManage then stays pending behind FAULTMASK).
#[test]
fn lazy_fp_save_uses_the_recorded_priority_not_faultmask() {
    // SysTick handler: cpsid f; vmov.f32 s1, #1.0; bx lr
    let mut sys =
        lazy_fp_owned_by_unprivileged_thread(FAULTS_ENA, &[0xB671, 0xEEF7, 0x0A00, 0x4770]);
    step(&mut sys); // cpsid f
    assert!(arm(&sys).reg.faultmask);
    step(&mut sys); // vmov: lazy save denied
    assert_eq!(sys.scs0.cfsr(), cfsr::MLSPERR);
    assert_eq!(sys.scs0.vectactive(), 15, "MemManage blocked by FAULTMASK");
    assert_ne!(sys.scs0.shcsr() & shcsr::MEMFAULTPENDED, 0, "pended");
}

// ----- exclusives ----------------------------------------------------

#[test]
fn denied_ldrex_leaves_the_global_monitor_untouched() {
    // ldrex r0, [r1]
    let mut sys = boot(&[0xE851, 0x0F00]);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.r[1] = KSTACK_BASE;
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.global_monitor.reservation(0), None);
    assert_eq!(arm(&sys).local_monitor, None);
}

#[test]
fn denied_strex_keeps_the_reservation_and_memory() {
    // ldrex r0, [r1]; strex r2, r0, [r1]
    const SHARED: u32 = 0x2002_1000;
    let mut sys = boot(&[0xE851, 0x0F00, 0xE841, 0x0200]);
    region(&mut sys, 3, SHARED, SHARED + 0xFF, 0b01, true, true);
    unprivileged(&mut sys);
    arm_mut(&mut sys).reg.r[1] = SHARED + 0x40;
    sys.bus
        .sram_mut()
        .load(SHARED + 0x40, &0x0BAD_CAFEu32.to_le_bytes());
    step(&mut sys);
    assert!(sys.global_monitor.reservation(0).is_some());
    // The shared region becomes read-only for everyone.
    region(&mut sys, 3, SHARED, SHARED + 0xFF, 0b11, true, true);
    arm_mut(&mut sys).reg.r[0] = 0x600D;
    step(&mut sys);
    assert_memmanage(&sys, cfsr::DACCVIOL | cfsr::MMARVALID);
    assert_eq!(sys.scs0.mmfar(), SHARED + 0x40);
    assert!(
        sys.global_monitor.reservation(0).is_some(),
        "global reservation kept"
    );
    assert_eq!(mem(&sys, SHARED + 0x40), 0x0BAD_CAFE);
    let psp = arm(&sys).reg.sp_process();
    assert_eq!(mem(&sys, psp + 8), 0, "stacked r2: no STREX status written");
}

// ----- HFNMIENA ------------------------------------------------------

/// Privileged thread load with PRIVDEFENA = 0 and MemManage disabled:
/// DACCVIOL escalates to HardFault, whose handler repeats the load.
fn hardfault_reload(hfnmiena: bool) -> Rp2350System {
    // thread: ldr r0, [r1]   HardFault handler: ldr r0, [r1]; bx lr
    let mut sys = boot(&[0x6808]);
    load_halfwords(&mut sys, HANDLER2, &[0x6808, 0x4770]);
    sys.bus
        .sram_mut()
        .load(VTOR + 4 * 3, &(HANDLER2 | 1).to_le_bytes());
    sys.scs0.write(0xD24, 0);
    let hf = if hfnmiena { ctrl::HFNMIENA } else { 0 };
    sys.mpu0.write(reg::CTRL, ctrl::ENABLE | hf);
    arm_mut(&mut sys).reg.r[1] = NO_REGION;
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 3, "escalated to HardFault");
    sys
}

#[test]
fn hardfault_handler_bypasses_the_mpu_without_hfnmiena() {
    let mut sys = hardfault_reload(false);
    step(&mut sys);
    assert_eq!(arm(&sys).reg.pc(), HANDLER2 + 2, "load retired");
}

#[test]
fn hardfault_handler_is_checked_with_hfnmiena_and_locks_up() {
    let mut sys = hardfault_reload(true);
    assert!(!sys.step_one(), "lockup");
    let lockup = sys.lockup().expect("lockup");
    assert_eq!(lockup.cause, FaultCause::DAccViol { address: NO_REGION });
    assert_eq!(lockup.active_exception, 3);
}

#[test]
fn faultmask_turns_the_mpu_off_without_hfnmiena() {
    let mut sys = boot(&[0x6808]);
    sys.mpu0.write(reg::CTRL, ctrl::ENABLE);
    arm_mut(&mut sys).reg.r[1] = NO_REGION;
    arm_mut(&mut sys).reg.faultmask = true;
    step(&mut sys);
    assert_eq!(sys.scs0.vectactive(), 0);
    assert_eq!(arm(&sys).reg.pc(), CODE + 2);
}

// ----- core 1 --------------------------------------------------------

#[test]
fn launch_core1_resets_its_mpu() {
    let mut sys = Rp2350System::new();
    sys.mpu1.write(reg::RNR, 2);
    sys.mpu1.write(reg::RBAR, TASK | 0b011);
    sys.mpu1.write(reg::RLAR, (TASK_END - 0x20) | 1);
    sys.mpu1.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
    sys.launch_core1(CODE | 1, KSTACK, VTOR);
    assert_eq!(sys.mpu1, Mpu::new());
    assert_eq!(sys.mpu1.read(reg::CTRL), 0);
}

// ----- firmware ------------------------------------------------------

fn symbols(elf: &[u8]) -> HashMap<String, u32> {
    let file = object::File::parse(elf).expect("ELF parse");
    file.symbols()
        .filter_map(|s| Some((s.name().ok()?.to_string(), s.address() as u32 & !1)))
        .collect()
}

const REC: u32 = 0x2003_E000;

#[test]
fn asm_firmware_mpu_scenarios() {
    let Some(elf) = essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "mpu")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let sym = symbols(&elf);
    let at = |name: &str| *sym.get(name).unwrap_or_else(|| panic!("symbol {name}"));

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let done = at("all_done");
    let mut steps = 0;
    while arm(&sys).reg.pc() != done {
        step(&mut sys);
        steps += 1;
        assert!(steps < 20_000, "firmware did not finish");
    }
    let rec = |i: u32| mem(&sys, REC + 4 * i);
    let fault = |i: u32| {
        // Fault records start at REC + 0x100, 6 words each:
        // IPSR, CFSR, MMFAR, BFAR, stacked PC, HFSR.
        let b = REC + 0x100 + 24 * i;
        (0..6).map(|o| mem(&sys, b + 4 * o)).collect::<Vec<_>>()
    };
    assert_eq!(rec(0), 0x600D_600D, "all scenarios ran");
    // S1: SDK-style init through the aliases.
    assert_eq!(rec(1), 0x0000_0800, "MPU_TYPE: DREGION = 8");
    assert_eq!(rec(2), 0x5, "MPU_CTRL = ENABLE | PRIVDEFENA");
    assert_eq!(sys.mpu0.read(reg::MAIR0), 0x0000_0444);
    // S2: unprivileged task.
    assert_eq!(rec(3), 0x7A5C, "task store to its own RAM");
    assert_eq!(
        fault(0),
        vec![
            4,
            cfsr::DACCVIOL | cfsr::MMARVALID,
            at("kernel_data"),
            0,
            at("s2_kload"),
            0
        ]
    );
    assert_eq!(
        fault(1),
        vec![
            5,
            cfsr::PRECISERR | cfsr::BFARVALID,
            at("kernel_data"),
            MPU_CTRL,
            at("s2_mpu_store"),
            0
        ]
    );
    assert_eq!(fault(2)[..2], [4, cfsr::DACCVIOL | cfsr::MMARVALID]);
    assert_eq!(fault(2)[4], at("s2_code_store"));
    assert_eq!(rec(4), 0, "back in privileged Thread mode (CONTROL)");
    // S3: per-task region switch: task B's RAM, then task A's again.
    assert_eq!(fault(3)[4], at("s3_task_b_reads_a"));
    assert_eq!(fault(3)[2], at("task_a_ram"));
    assert_eq!(rec(5), 0xB0B0, "task B wrote its own RAM");
    // S4: XN SRAM.
    assert_eq!(fault(4)[..2], [4, cfsr::IACCVIOL]);
    assert_eq!(fault(4)[4], at("ram_code"));
    assert_eq!(rec(6), 0x5A5A, "RAM code ran with the MPU off");
    // S5: LDRT from privileged code.
    assert_eq!(rec(7), 0x1DEA, "privileged LDR");
    assert_eq!(
        fault(5)[..3],
        [4, cfsr::DACCVIOL | cfsr::MMARVALID, at("kernel_data")]
    );
    assert_eq!(fault(5)[4], at("s5_ldrt"));
    assert_eq!(rec(8), 6, "fault records");
}
