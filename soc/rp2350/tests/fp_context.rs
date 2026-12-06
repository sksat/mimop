//! FP context creation on the RP2350 Cortex-M33: FPCCR.ASPEN, FPDSCR and
//! CONTROL.FPCA (ARMv8-M `ExecuteFPCheck`).
//!
//! When an FP instruction passes the CPACR gate with CONTROL.FPCA = 0 and
//! FPCCR.ASPEN = 1, it opens a new FP context first: CONTROL.FPCA = 1 and
//! FPSCR = FPDSCR (AHP / DN / FZ / RMode from FPDSCR; NZCV and the
//! cumulative exception flags start at 0 because FPDSCR has no such bits).
//! With ASPEN = 0 nothing happens automatically. A NOCP instruction or one
//! skipped by its IT condition never gets that far.
//!
//! Layer 1 drives single instructions on the full system; layer 2 runs the
//! `fp_context.s` firmware, which programs the registers through the CPU
//! bus and observes the behaviour across SVC handlers.

use essiun_rp2350::cpu::CpuState;
use essiun_rp2350::scs::{OFFSET_FPCCR, OFFSET_FPDSCR, fpccr};
use essiun_rp2350::system::{CpuCore, FaultPolicy, Rp2350System};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const CODE_BASE: u32 = 0x2000_0000;
const STACK_TOP: u32 = 0x2008_0000;
const CPACR_FULL: u32 = 0x00F0_0000;
const FPCA: u8 = 1 << 2;

const IXC: u32 = 1 << 4;
const FZ: u32 = 1 << 24;
const DN: u32 = 1 << 25;
const AHP: u32 = 1 << 26;
const RP: u32 = 1 << 22;
const RZ: u32 = 3 << 22;
/// NZCV + every cumulative flag + IDC: none of it survives a new context.
const DIRTY_FPSCR: u32 = 0xF800_009F;

const VMOV_S0_S1: (u16, u16) = (0xEEB0, 0x0A60);
const VADD_S0_S1_S2: (u16, u16) = (0xEE30, 0x0A81);
const VMRS_R0_FPSCR: (u16, u16) = (0xEEF1, 0x0A10);
const VMSR_FPSCR_R0: (u16, u16) = (0xEEE1, 0x0A10);

fn state(sys: &Rp2350System) -> &CpuState {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn state_mut(sys: &mut Rp2350System) -> &mut CpuState {
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

/// A system with `code` at CODE_BASE (followed by `B .`), the FPU enabled
/// through CPACR, FPSCR = `fpscr` and CONTROL = `control`.
fn setup(code: &[u16], fpscr: u32, control: u8) -> Rp2350System {
    let mut bytes = Vec::new();
    for hw in code.iter().chain(&[0xE7FE]) {
        bytes.extend_from_slice(&hw.to_le_bytes());
    }
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(CODE_BASE, &bytes);
    sys.scs0.write(0xD88, CPACR_FULL);
    let st = state_mut(&mut sys);
    st.reg.set_pc(CODE_BASE);
    st.reg.set_sp_main(STACK_TOP);
    st.reg.set_lr(0xFFFF_FFFF);
    st.reg.fpscr = fpscr;
    st.reg.set_control(control);
    sys
}

fn step(sys: &mut Rp2350System) {
    assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
}

#[test]
fn new_context_loads_fpscr_from_fpdscr_and_sets_fpca() {
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], DIRTY_FPSCR, 0);
    sys.scs0.write(OFFSET_FPDSCR, AHP | DN | FZ | RZ);
    step(&mut sys);
    let st = state(&sys);
    assert_eq!(st.reg.pc(), CODE_BASE + 4);
    assert_eq!(st.reg.control() & FPCA, FPCA, "ASPEN=1 sets FPCA");
    assert_eq!(
        st.reg.fpscr,
        AHP | DN | FZ | RZ,
        "FPSCR = FPDSCR: NZCV / IDC / cumulative flags cleared"
    );
}

#[test]
fn new_context_uses_the_fpdscr_reset_value() {
    // FPDSCR resets to 0: a new context starts at RN with no flags.
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], DIRTY_FPSCR | RZ | FZ, 0);
    step(&mut sys);
    assert_eq!(state(&sys).reg.fpscr, 0);
    assert_eq!(state(&sys).reg.control() & FPCA, FPCA);
}

#[test]
fn active_context_keeps_its_fpscr() {
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], DIRTY_FPSCR, FPCA);
    sys.scs0.write(OFFSET_FPDSCR, AHP | DN | FZ | RZ);
    step(&mut sys);
    assert_eq!(state(&sys).reg.fpscr, DIRTY_FPSCR, "FPCA=1: no new context");
    assert_eq!(state(&sys).reg.control() & FPCA, FPCA);
}

#[test]
fn aspen_clear_neither_sets_fpca_nor_loads_fpdscr() {
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], DIRTY_FPSCR, 0);
    sys.scs0.write(OFFSET_FPCCR, fpccr::LSPEN);
    sys.scs0.write(OFFSET_FPDSCR, AHP | DN | FZ | RZ);
    step(&mut sys);
    let st = state(&sys);
    assert_eq!(st.reg.pc(), CODE_BASE + 4, "the instruction still executes");
    assert_eq!(st.reg.control() & FPCA, 0, "ASPEN=0: FPCA not set");
    assert_eq!(st.reg.fpscr, DIRTY_FPSCR, "ASPEN=0: FPSCR inherited");
}

#[test]
fn lspen_does_not_affect_context_creation() {
    // LSPEN only selects lazy vs eager stacking: ASPEN alone decides
    // context creation.
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], DIRTY_FPSCR, 0);
    sys.scs0.write(OFFSET_FPCCR, fpccr::ASPEN);
    sys.scs0.write(OFFSET_FPDSCR, DN);
    step(&mut sys);
    assert_eq!(state(&sys).reg.fpscr, DN);
    assert_eq!(state(&sys).reg.control() & FPCA, FPCA);
}

#[test]
fn first_instruction_computes_under_the_fpdscr_rounding_mode() {
    // 1.0 + 2^-30: RN gives 1.0, RP gives the next float up. The thread
    // FPSCR says RN; FPDSCR says RP, and the new context wins.
    let mut sys = setup(&[VADD_S0_S1_S2.0, VADD_S0_S1_S2.1], 0, 0);
    sys.scs0.write(OFFSET_FPDSCR, RP);
    let st = state_mut(&mut sys);
    st.reg.s[1] = 0x3F80_0000;
    st.reg.s[2] = 0x3080_0000;
    step(&mut sys);
    let st = state(&sys);
    assert_eq!(st.reg.s[0], 0x3F80_0001, "rounded toward +inf");
    assert_eq!(st.reg.fpscr, RP | IXC);
}

#[test]
fn vmrs_as_first_instruction_reads_the_fpdscr_value() {
    let mut sys = setup(&[VMRS_R0_FPSCR.0, VMRS_R0_FPSCR.1], DIRTY_FPSCR, 0);
    sys.scs0.write(OFFSET_FPDSCR, AHP | RZ);
    step(&mut sys);
    assert_eq!(state(&sys).reg.r[0], AHP | RZ);
    assert_eq!(state(&sys).reg.control() & FPCA, FPCA);
}

#[test]
fn vmsr_as_first_instruction_overrides_the_fpdscr_value() {
    // ExecuteFPCheck runs before the instruction body: the VMSR value is
    // what remains.
    let mut sys = setup(&[VMSR_FPSCR_R0.0, VMSR_FPSCR_R0.1], 0, 0);
    sys.scs0.write(OFFSET_FPDSCR, AHP | DN | FZ | RZ);
    state_mut(&mut sys).reg.r[0] = 0x8000_0000 | RP;
    step(&mut sys);
    assert_eq!(state(&sys).reg.fpscr, 0x8000_0000 | RP);
    assert_eq!(state(&sys).reg.control() & FPCA, FPCA);
}

#[test]
fn nocp_instruction_does_not_open_a_context() {
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], DIRTY_FPSCR, 0);
    sys.scs0.write(0xD88, 0); // FPU disabled
    sys.scs0.write(OFFSET_FPDSCR, AHP | DN | FZ | RZ);
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    assert!(!sys.step_one(), "NOCP halts before delivery");
    let st = state(&sys);
    assert_eq!(st.reg.control() & FPCA, 0);
    assert_eq!(st.reg.fpscr, DIRTY_FPSCR);
}

#[test]
fn it_skipped_instruction_does_not_open_a_context() {
    // IT NE; VMOVNE.F32 s0, s1 with Z = 1: the VMOV is skipped.
    let mut sys = setup(&[0xBF18, VMOV_S0_S1.0, VMOV_S0_S1.1], DIRTY_FPSCR, 0);
    sys.scs0.write(OFFSET_FPDSCR, AHP | DN | FZ | RZ);
    state_mut(&mut sys).reg.apsr.z = true;
    step(&mut sys);
    step(&mut sys);
    let st = state(&sys);
    assert_eq!(st.reg.pc(), CODE_BASE + 6);
    assert_eq!(st.reg.control() & FPCA, 0);
    assert_eq!(st.reg.fpscr, DIRTY_FPSCR);
}

// ---------------------------------------------------------------------------
// Layer 2: firmware
// ---------------------------------------------------------------------------

const REC: u32 = 0x2003_E000;

fn mem(sys: &Rp2350System, addr: u32) -> u32 {
    sys.bus.sram().read32(addr).expect("SRAM address")
}

fn symbols(elf: &[u8]) -> HashMap<String, u32> {
    let file = object::File::parse(elf).expect("ELF parse");
    file.symbols()
        .filter_map(|s| Some((s.name().ok()?.to_string(), s.address() as u32 & !1)))
        .collect()
}

#[test]
fn asm_firmware_fp_context_creation() {
    let Some(elf) =
        essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "fp_context")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let done = symbols(&elf)["all_done"];
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let mut steps = 0;
    while state(&sys).reg.pc() != done {
        step(&mut sys);
        steps += 1;
        assert!(steps < 10_000, "firmware did not finish");
    }
    let rec = |off: u32| mem(&sys, REC + off);
    assert_eq!(rec(0x60), 0x600D_600D, "all scenarios ran");

    // R: reset values and masks through the CPU bus.
    assert_eq!(rec(0x00), 0xC000_0000, "FPCCR reset: ASPEN | LSPEN");
    assert_eq!(rec(0x04), 0, "FPDSCR reset");
    assert_eq!(
        rec(0x08),
        0xC000_077B,
        "FPCCR: lazy state R/W, Security Extension fields RAZ/WI"
    );
    assert_eq!(rec(0x0C), 0x07C0_0000, "FPDSCR: AHP/DN/FZ/RMode");
    assert_eq!(rec(0x10), 0xFFFF_FFF8, "FPCAR: [2:0] RES0");

    // S1: ASPEN = 1.
    let thread_fpscr = 0x8000_0000 | IXC; // N | RN, IXC from the RN add
    assert_eq!(rec(0x14), thread_fpscr);
    assert_eq!(rec(0x18) & FPCA as u32, 0, "entry clears FPCA");
    assert_eq!(rec(0x1C), 0x3F80_0001, "handler rounds with FPDSCR's RP");
    assert_eq!(rec(0x20) & FPCA as u32, FPCA as u32, "FP insn sets FPCA");
    assert_eq!(
        rec(0x24),
        AHP | DN | FZ | RP | IXC,
        "FPSCR = FPDSCR (+ IXC)"
    );
    assert_eq!(rec(0x28), 0xFFFF_FFE9, "extended frame (FType = 0)");
    assert_eq!(rec(0x2C), thread_fpscr, "thread FPSCR stacked");
    assert_eq!(rec(0x30), thread_fpscr, "thread FPSCR restored");
    assert_eq!(rec(0x34) & FPCA as u32, FPCA as u32);

    // S2: ASPEN = 0: the handler inherits the thread context.
    assert_eq!(
        rec(0x38),
        0x3F80_0000,
        "handler rounds with the thread's RN"
    );
    assert_eq!(rec(0x3C) & FPCA as u32, 0, "ASPEN = 0: FPCA stays 0");
    assert_eq!(rec(0x40), thread_fpscr, "FPSCR inherited");
    assert_eq!(rec(0x44), 0xFFFF_FFE9, "thread FPCA was 1: extended frame");

    // S3: ASPEN = 0 and Thread FPCA = 0: no context, basic frame.
    assert_eq!(rec(0x48) & FPCA as u32, 0);
    assert_eq!(rec(0x4C), 0xFFFF_FFF9, "basic frame (FType = 1)");
}
