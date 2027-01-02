//! Lazy FP context preservation on the RP2350 Cortex-M33 (ARMv8-M
//! FPCCR.LSPEN / LSPACT, FPCAR, `PreserveFPState`) and VLSTM / VLLDM.
//!
//! With FPCCR.LSPEN = 1 (the reset value) an exception taken from a
//! context with CONTROL.FPCA = 1 only *reserves* the FP area of the
//! extended frame and records it (FPCAR, LSPACT, USER / THREAD / *RDY /
//! SPLIMVIOL). The first FP instruction executed while LSPACT = 1 stores
//! S0-S15 / FPSCR there before it does anything else; a return with
//! LSPACT still set skips the reload. Faults during that save escalate
//! through the captured *RDY bits.
//!
//! Layer 1 drives single instructions on the full system with the lazy
//! state set up directly; layer 2 runs the `fp_lazy.s` firmware.

use mimop_rp2350::cpu::CpuState;
use mimop_rp2350::scs::{OFFSET_FPCCR, OFFSET_FPDSCR, fpccr, hfsr};
use mimop_rp2350::system::{CpuCore, Rp2350System};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const CODE_BASE: u32 = 0x2000_0000;
const VTOR: u32 = 0x2000_8000;
const HANDLERS: u32 = 0x2000_9000;
const STACK_TOP: u32 = 0x2008_0000;
const AREA: u32 = 0x2003_0000;
const CPACR_FULL: u32 = 0x00F0_0000;
const CPACR_PRIV_ONLY: u32 = 0x0050_0000;
const SFPA: u8 = 8;
const FPCA: u8 = 1 << 2;
const SHCSR: u32 = 0xD24;
const BUSFAULTENA: u32 = 1 << 17;
const USGFAULTENA: u32 = 1 << 18;
const CFSR_NOCP: u32 = 1 << 19;
const CFSR_LSPERR: u32 = 1 << 13;

const VMOV_S0_S1: (u16, u16) = (0xEEB0, 0x0A60);
const VLSTM_R0: (u16, u16) = (0xEC20, 0x0A00);
const VLLDM_R0: (u16, u16) = (0xEC30, 0x0A00);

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

fn handler(exc: u32) -> u32 {
    HANDLERS + 0x10 * exc
}

fn mem(sys: &Rp2350System, addr: u32) -> u32 {
    sys.bus.sram().read32(addr).expect("SRAM address")
}

/// `code` at CODE_BASE (followed by `B .`), a vector table whose handlers
/// are all `B .`, the FPU enabled, privileged Thread mode with S0-S15 =
/// 0x4000_0000 + n, FPSCR = 0x0040_0000 (RP) and CONTROL = `control`.
fn setup(code: &[u16], control: u8) -> Rp2350System {
    let mut bytes = Vec::new();
    for hw in code.iter().chain(&[0xE7FE]) {
        bytes.extend_from_slice(&hw.to_le_bytes());
    }
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(CODE_BASE, &bytes);
    for n in 1..48 {
        sys.bus
            .sram_mut()
            .load(VTOR + 4 * n, &(handler(n) | 1).to_le_bytes());
        sys.bus
            .sram_mut()
            .load(handler(n), &0xE7FEu16.to_le_bytes());
    }
    sys.scs0.write(0xD08, VTOR);
    sys.scs0.write(0xD88, CPACR_FULL);
    let st = state_mut(&mut sys);
    st.reg.set_pc(CODE_BASE);
    st.reg.set_sp_main(STACK_TOP);
    st.reg.set_lr(0xFFFF_FFFF);
    for (i, s) in st.reg.s.iter_mut().enumerate() {
        *s = 0x4000_0000 + i as u32;
    }
    st.reg.fpscr = 0x0040_0000;
    st.reg.set_control(control);
    sys
}

fn step(sys: &mut Rp2350System) {
    assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
}

fn lspact(sys: &Rp2350System) -> bool {
    sys.scs0.fpccr() & fpccr::LSPACT != 0
}

#[test]
fn first_fp_instruction_saves_the_deferred_context_then_opens_its_own() {
    // A handler (FPCA = 0) with a lazy save outstanding at AREA.
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], 0);
    sys.scs0.write(OFFSET_FPDSCR, 0x0300_0000); // DN | FZ
    sys.scs0
        .activate_lazy_fp(AREA, fpccr::THREAD | fpccr::HFRDY);
    sys.bus
        .sram_mut()
        .load(AREA + 0x44, &0x5EED_5EEDu32.to_le_bytes());
    step(&mut sys);
    for i in 0..16 {
        assert_eq!(mem(&sys, AREA + 4 * i), 0x4000_0000 + i, "S{i} saved");
    }
    assert_eq!(mem(&sys, AREA + 0x40), 0x0040_0000, "the *old* FPSCR saved");
    assert_eq!(
        mem(&sys, AREA + 0x44),
        0x5EED_5EED,
        "reserved word untouched"
    );
    assert!(!lspact(&sys), "LSPACT cleared");
    let st = state(&sys);
    assert_eq!(st.reg.pc(), CODE_BASE + 4, "the instruction then executes");
    assert_eq!(st.reg.s[0], 0x4000_0001, "VMOV s0, s1");
    assert_eq!(st.reg.control() & FPCA, FPCA, "new FP context opened");
    assert_eq!(st.reg.fpscr, 0x0300_0000, "FPSCR = FPDSCR after the save");
}

#[test]
fn lspact_is_honoured_even_with_fpca_set() {
    // ExecuteFPCheck tests LSPACT before (and independently of) FPCA.
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], FPCA | SFPA);
    sys.scs0.activate_lazy_fp(AREA, fpccr::HFRDY);
    step(&mut sys);
    assert_eq!(mem(&sys, AREA), 0x4000_0000);
    assert!(!lspact(&sys));
    assert_eq!(
        state(&sys).reg.fpscr,
        0x0040_0000,
        "FPCA = 1: no new context"
    );
}

#[test]
fn lspact_clear_saves_nothing() {
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], 0);
    sys.scs0.write(0xF38, AREA); // FPCAR, but no LSPACT
    step(&mut sys);
    assert_eq!(mem(&sys, AREA), 0);
}

#[test]
fn splimviol_skips_the_stores_but_clears_lspact() {
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], 0);
    sys.scs0
        .activate_lazy_fp(AREA, fpccr::HFRDY | fpccr::SPLIMVIOL);
    step(&mut sys);
    assert_eq!(mem(&sys, AREA), 0, "nothing stored below the limit");
    assert!(!lspact(&sys));
    assert_eq!(state(&sys).reg.pc(), CODE_BASE + 4);
}

#[test]
fn background_context_without_fpu_access_takes_nocp() {
    // CP10 privileged-only; the FP state belongs to an unprivileged
    // context (USER = 1) while the current, privileged one may use the FPU.
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], 0);
    sys.scs0.write(0xD88, CPACR_PRIV_ONLY);
    sys.scs0.write(SHCSR, USGFAULTENA);
    sys.scs0
        .activate_lazy_fp(AREA, fpccr::USER | fpccr::HFRDY | fpccr::UFRDY);
    step(&mut sys);
    assert_eq!(state(&sys).reg.exception_number, 6, "UsageFault taken");
    assert_eq!(sys.scs0.cfsr(), CFSR_NOCP);
    assert_eq!(mem(&sys, AREA), 0, "nothing stored");
    assert!(lspact(&sys), "abandoned instruction keeps LSPACT");
    // Stacked PC = the FP instruction (it did not retire).
    let sp = state(&sys).reg.sp_main();
    assert_eq!(mem(&sys, sp + 24), CODE_BASE);
}

#[test]
fn lazy_save_bus_error_escalates_without_bfrdy() {
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], 0);
    sys.scs0.write(SHCSR, BUSFAULTENA);
    sys.scs0.activate_lazy_fp(0x3000_0000, fpccr::HFRDY);
    step(&mut sys);
    assert_eq!(state(&sys).reg.exception_number, 3, "HardFault");
    assert_eq!(sys.scs0.cfsr(), CFSR_LSPERR);
    assert_eq!(sys.scs0.hfsr(), 1 << 30, "FORCED");
}

#[test]
fn lazy_save_bus_error_with_hfrdy_clear_locks_up() {
    // The owning context ran at priority -1 (HFRDY = 0) and so does the
    // current one (FAULTMASK): the fault cannot be taken anywhere.
    let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], 0);
    sys.scs0.activate_lazy_fp(0x3000_0000, 0);
    state_mut(&mut sys).reg.faultmask = true;
    assert!(!sys.step_one());
    let reason = sys.halt_reason().unwrap_or_default().to_string();
    assert!(reason.contains("lockup"), "{reason}");
    assert!(reason.contains("LSPERR"), "{reason}");
}

#[test]
fn fpccr_lspen_round_trips_through_the_reset_value() {
    let sys = Rp2350System::new();
    assert_eq!(sys.scs0.read(OFFSET_FPCCR), fpccr::RESET | fpccr::S);
}

#[test]
fn secure_context_opens_when_either_bit_is_missing() {
    for control in [0, FPCA, SFPA] {
        let mut sys = setup(&[VMOV_S0_S1.0, VMOV_S0_S1.1], control);
        sys.scs0.write(OFFSET_FPDSCR, 0x02000000);
        step(&mut sys);
        assert_eq!(state(&sys).reg.control(), FPCA | SFPA);
        assert_eq!(state(&sys).reg.fpscr, 0x02000000);
    }
}

#[test]
fn secure_msr_sfpa_is_unprivileged() {
    for control in [0, 1] {
        let mut sys = setup(&[0xf380, 0x8814, 0xf3ef, 0x8114], control);
        state_mut(&mut sys).reg.r[0] = 12;
        step(&mut sys);
        step(&mut sys);
        assert_eq!(state(&sys).reg.r[1], if control == 0 { 12 } else { 9 });
    }
}

#[test]
fn basic_exception_restores_sfpa_independently_of_fpca() {
    let mut sys = setup(&[0xdf00], SFPA);
    sys.bus
        .sram_mut()
        .load(handler(11), &0x4770u16.to_le_bytes());
    step(&mut sys);
    assert_eq!(state(&sys).reg.control(), 0);
    assert_ne!(mem(&sys, STACK_TOP - 4) & (1 << 20), 0);
    step(&mut sys);
    assert_eq!(state(&sys).reg.control(), SFPA);
}

#[test]
fn ts_includes_callee_registers_and_clears_the_bank() {
    for lazy in [0, fpccr::LSPEN] {
        let mut sys = setup(
            &[
                VLSTM_R0.0,
                VLSTM_R0.1,
                VMOV_S0_S1.0,
                VMOV_S0_S1.1,
                VLLDM_R0.0,
                VLLDM_R0.1,
            ],
            SFPA | FPCA,
        );
        sys.scs0.write(OFFSET_FPCCR, fpccr::S | fpccr::TS | lazy);
        state_mut(&mut sys).reg.r[0] = AREA;
        let saved = state(&sys).reg.s;
        step(&mut sys);
        step(&mut sys);
        assert_eq!(mem(&sys, AREA + 0x48), saved[16]);
        assert_eq!(mem(&sys, AREA + 0x84), saved[31]);
        assert_eq!(state(&sys).reg.s, [0; 32]);
        assert_eq!(state(&sys).reg.fpscr, 0);
        step(&mut sys);
        assert_eq!(state(&sys).reg.s, saved);
    }
}

#[test]
fn ts_exception_frame_includes_s16_to_s31() {
    for lazy in [0, fpccr::LSPEN] {
        let mut sys = setup(&[0xdf00], SFPA | FPCA);
        sys.scs0.write(OFFSET_FPCCR, fpccr::S | fpccr::TS | lazy);
        sys.bus
            .sram_mut()
            .load(handler(11), &[0xb0, 0xee, 0x60, 0x0a, 0x70, 0x47]);
        let saved = state(&sys).reg.s;
        step(&mut sys);
        assert_eq!(state(&sys).reg.sp(), STACK_TOP - 168);
        step(&mut sys);
        assert_eq!(state(&sys).reg.s, [0; 32]);
        assert_eq!(mem(&sys, STACK_TOP - 4), saved[31]);
        step(&mut sys);
        assert_eq!(state(&sys).reg.s, saved);
        assert_eq!(state(&sys).reg.sp(), STACK_TOP);
    }
}

fn transfer(insn: (u16, u16), control: u8, addr: u32) -> Rp2350System {
    let mut sys = setup(&[insn.0, insn.1], control);
    state_mut(&mut sys).reg.r[0] = addr;
    sys.scs0.write(SHCSR, USGFAULTENA | BUSFAULTENA);
    sys
}

#[test]
fn secure_transfer_checks_in_order() {
    for insn in [VLSTM_R0, VLLDM_R0] {
        let mut sys = transfer(insn, FPCA, 3);
        sys.scs0.write(0xd88, 0);
        sys.scs0.activate_lazy_fp(AREA, 0);
        step(&mut sys);
        assert_eq!(state(&sys).reg.control(), FPCA);
        assert!(lspact(&sys));
        for (cpacr, expected) in [(0, CFSR_NOCP), (CPACR_FULL, 1 << 24)] {
            let mut sys = transfer(insn, SFPA, 4);
            sys.scs0.write(0xd88, cpacr);
            step(&mut sys);
            assert_eq!(sys.scs0.cfsr(), expected);
            assert_eq!(state(&sys).reg.exception_number, 6);
            assert_eq!(state(&sys).reg.control(), 0);
            assert_ne!(mem(&sys, STACK_TOP - 4) & (1 << 20), 0);
        }
        let mut sys = transfer(insn, SFPA, 0x30000000);
        sys.scs0.write(OFFSET_FPCCR, fpccr::S);
        step(&mut sys);
        assert_eq!(state(&sys).reg.exception_number, 5);
        assert_eq!(mem(&sys, STACK_TOP - 8), CODE_BASE);
        assert_eq!(state(&sys).reg.s[0], 0x40000000);
    }
}

#[test]
fn lazy_save_and_unaligned_cancel() {
    let mut sys = setup(
        &[VLSTM_R0.0, VLSTM_R0.1, VLLDM_R0.0, VLLDM_R0.1],
        SFPA | FPCA | 1,
    );
    sys.scs0.write(SHCSR, BUSFAULTENA | USGFAULTENA);
    state_mut(&mut sys).reg.r[0] = AREA;
    step(&mut sys);
    assert_eq!(state(&sys).reg.control(), SFPA | 1);
    assert_eq!(sys.scs0.fpcar(), AREA);
    assert_eq!(
        sys.scs0.fpccr(),
        fpccr::RESET
            | fpccr::S
            | fpccr::LSPACT
            | fpccr::USER
            | fpccr::THREAD
            | fpccr::HFRDY
            | fpccr::BFRDY
            | fpccr::UFRDY
    );
    assert_eq!(mem(&sys, AREA), 0);
    state_mut(&mut sys).reg.r[0] = 3;
    step(&mut sys);
    assert!(!lspact(&sys));
    assert_eq!(state(&sys).reg.control(), SFPA | FPCA | 1);
    assert_eq!(state(&sys).reg.fpscr, 0x00400000);
}

#[test]
fn eager_round_trip_without_aspen() {
    let mut sys = setup(
        &[VLSTM_R0.0, VLSTM_R0.1, VLLDM_R0.0, VLLDM_R0.1],
        SFPA | FPCA,
    );
    sys.scs0.write(OFFSET_FPCCR, fpccr::S);
    state_mut(&mut sys).reg.r[0] = AREA;
    let saved = state(&sys).reg.s;
    step(&mut sys);
    assert_eq!(state(&sys).reg.control(), SFPA);
    assert_eq!(mem(&sys, AREA + 64), 0x00400000);
    for i in 0..16 {
        assert_eq!(mem(&sys, AREA + 4 * i), 0x40000000 + i);
    }
    state_mut(&mut sys).reg.s[..16].fill(0);
    state_mut(&mut sys).reg.fpscr = 0;
    step(&mut sys);
    assert_eq!(state(&sys).reg.control(), SFPA | FPCA);
    assert_eq!(state(&sys).reg.s, saved);
    assert_eq!(state(&sys).reg.fpscr, 0x00400000);
}

#[test]
fn vlstm_conflict_stops_before_alignment() {
    let mut sys = transfer(VLSTM_R0, SFPA, 3);
    sys.scs0.activate_lazy_fp(AREA, 0);
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    // The save that is still due ranks above the alignment: LSERR, which
    // escalates because SecureFault is disabled.
    assert_eq!(state(&sys).reg.exception_number, 3);
    assert_eq!(sys.scs0.hfsr(), hfsr::FORCED);
    assert_eq!(sys.scs0.read(0xDE4), 0x80);
    assert_eq!(sys.scs0.cfsr(), 0);
}

#[test]
fn late_frame_fault_keeps_the_instruction_restartable() {
    for insn in [VLSTM_R0, VLLDM_R0] {
        let addr = 0x2008_2000 - 0x80;
        let mut sys = transfer(insn, SFPA | FPCA, addr);
        sys.set_fault_policy(mimop_rp2350::system::FaultPolicy::HaltBeforeDelivery);
        sys.scs0.write(OFFSET_FPCCR, fpccr::S | fpccr::TS);
        let saved = state(&sys).reg.s;
        assert!(!sys.step_one());
        assert_eq!(state(&sys).reg.pc(), CODE_BASE);
        assert_eq!(state(&sys).reg.s, saved);
        assert_eq!(state(&sys).reg.fpscr, 0x0040_0000);
        assert_eq!(state(&sys).reg.control(), SFPA | FPCA);
        assert_eq!(mem(&sys, addr), 0);
    }
}

// ---------------------------------------------------------------------------
// Layer 2: firmware
// ---------------------------------------------------------------------------

const REC: u32 = 0x2003_E000;
const REC2: u32 = 0x2003_E800;
const FPSCR_H: u32 = 0x00C0_0000;
const SENTINEL: u32 = 0x5EED_5EED;
const FPSCR_THR: u32 = 0x8040_0000;

fn symbols(elf: &[u8]) -> HashMap<String, u32> {
    let file = object::File::parse(elf).expect("ELF parse");
    file.symbols()
        .filter_map(|s| Some((s.name().ok()?.to_string(), s.address() as u32 & !1)))
        .collect()
}

#[test]
fn asm_firmware_lazy_fp_context_preservation() {
    let Some(elf) = mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "fp_lazy")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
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
        assert!(steps < 50_000, "firmware did not finish");
    }
    let rec = |off: u32| mem(&sys, REC + off);
    let thread_s = |off: u32| (0..16).map(|i| rec(off + 4 * i)).collect::<Vec<_>>();
    let fp_init: Vec<u32> = (0..16).map(|i| 0x4000_0000 + i).collect();
    assert_eq!(rec(0x7C), 0x600D_600D, "all scenarios ran");
    let lazy = fpccr::S | fpccr::ASPEN | fpccr::LSPEN | fpccr::LSPACT;
    let thread_capture = fpccr::THREAD | fpccr::HFRDY | fpccr::BFRDY | fpccr::UFRDY;

    assert_eq!(thread_s(0x240), fp_init, "CMSE caller registers");
    assert_eq!(rec(0x64), FPSCR_THR);
    assert_eq!(rec(0x68), 10, "IRQ ran");
    assert_eq!(rec(0x6c) & 12, 8, "basic frame restores SFPA");
    // S1: entry only reserved the area and recorded it.
    assert_eq!(rec(0x00), lazy | thread_capture, "FPCCR in the handler");
    assert_eq!(rec(0x04), rec(0x08) + 0x20, "FPCAR = frame + 0x20");
    assert_eq!(rec(0x08), 0x2004_0000 - 104, "extended frame reserved");
    assert_eq!(rec(0x0C), SENTINEL, "FP area not written at entry");
    assert_eq!(rec(0x1C), 0, "none of the 18 FP-area words written");
    assert_eq!(rec(0x10), 0xFFFF_FFE9, "FType = 0");
    assert_eq!(rec(0x14) & fpccr::LSPACT, 0, "the return cleared LSPACT");
    assert_eq!(rec(0x18), FPSCR_THR, "FPSCR kept, not reloaded");
    assert_eq!(thread_s(0x100), fp_init, "S0-S15 kept, not reloaded");

    // S2: the first FP instruction saved the context.
    assert_eq!(rec(0x20), lazy | thread_capture);
    assert_eq!(rec(0x24), 0x4000_0000, "handler sees the thread S0");
    assert_eq!(rec(0x28) & fpccr::LSPACT, 0, "the save cleared LSPACT");
    assert_eq!(thread_s(0x140), fp_init, "S0-S15 saved to the frame");
    assert_eq!(rec(0x180), FPSCR_THR, "FPSCR saved to the frame");
    assert_eq!(rec(0x2C), FPSCR_THR, "thread FPSCR restored");
    assert_eq!(rec(0x30) & 4, 4, "thread FPCA restored");
    assert_eq!(thread_s(0x184), fp_init, "thread S0-S15 restored");

    // S3: LSPEN = 0 stacks eagerly.
    assert_eq!(rec(0x34), 0x4000_0000, "S0 stacked at entry");
    assert_eq!(rec(0x38), fpccr::ASPEN, "nothing recorded");

    // S4: the failed save pends BusFault (it cannot preempt SVCall) and
    // the FP instruction runs on without it.
    assert_eq!(rec(0x40) & fpccr::LSPACT, 0, "LSPACT cleared");
    assert_eq!(rec(0x44), CFSR_LSPERR);
    assert_eq!(rec(0x48), CFSR_LSPERR, "BusFault taken after the SVC");
    assert_eq!(rec(0x4C), 1);

    // S5: the BusFault preempts; the save is retried and succeeds.
    assert_eq!(rec(0x50), 0x4000_0000, "the retried VMOV read S0");
    assert_eq!(rec(0x54) & fpccr::LSPACT, 0);
    assert_eq!(rec(0x58), 2, "one more BusFault");
    assert_eq!(rec(0x5C), CFSR_LSPERR);
    assert_eq!(thread_s(0x1C4), fp_init, "context restored from the save");

    let r2 = |off: u32| mem(&sys, REC2 + off);
    let s16 = |off: u32| (0..16).map(|i| r2(off + 4 * i)).collect::<Vec<_>>();
    let fp_h: Vec<u32> = (0..16).map(|i| 0x5000_0000 + i).collect();
    let handler_capture = fpccr::HFRDY | fpccr::BFRDY | fpccr::UFRDY;

    // S7: IRQ1 preempts IRQ0 while the thread's save is outstanding. IRQ0
    // has no FP context, so IRQ1 gets a basic frame and FPCCR / FPCAR are
    // left alone; IRQ1's first FP insn stores the thread state into
    // IRQ0's (outer) frame.
    assert_eq!(r2(0x00), lazy | thread_capture, "FPCCR in IRQ0");
    assert_eq!(r2(0x04), r2(0x08) + 0x20, "FPCAR = IRQ0 frame + 0x20");
    assert_eq!(r2(0x0C), r2(0x00), "basic-frame entry keeps the capture");
    assert_eq!(r2(0x10), r2(0x04), "FPCAR still the outer frame");
    assert_eq!(r2(0x14), 0xFFFF_FFF1, "IRQ1: handler, basic frame");
    assert!(r2(0x18) + 32 <= r2(0x08) - 20, "IRQ1 frame below IRQ0's");
    assert_eq!(r2(0x1C), 0x4000_0000, "IRQ1 sees the thread S0");
    assert_eq!(r2(0x20) & fpccr::LSPACT, 0, "IRQ1's save cleared LSPACT");
    assert_eq!(s16(0x100), fp_init, "thread S0-S15 in the outer frame");
    assert_eq!(r2(0x140), FPSCR_THR, "thread FPSCR in the outer frame");
    assert_eq!(r2(0x24) & fpccr::LSPACT, 0, "still clear in IRQ0");
    assert_eq!(r2(0x28), FPSCR_THR, "thread FPSCR restored");
    assert_eq!(s16(0x144), fp_init, "thread S0-S15 restored");

    // S8 (b): IRQ0 owns an FP context; the nested lazy entry records a
    // fresh FPCAR (IRQ1's frame) with THREAD = 0, and the return clears
    // LSPACT without reloading.
    assert_eq!(r2(0x30), lazy | handler_capture, "FPCCR at IRQ1 entry");
    assert_eq!(r2(0x34), r2(0x3C) + 0x20, "FPCAR = IRQ1 frame + 0x20");
    assert_eq!(r2(0x38), 0xFFFF_FFE1, "IRQ1: handler, extended frame");
    assert_eq!(r2(0x40) & fpccr::LSPACT, 0, "the return cleared LSPACT");
    assert_eq!(r2(0x44), FPSCR_H, "IRQ0 FPSCR kept");
    assert_eq!(s16(0x184), fp_h, "IRQ0 S0-S15 kept");
    // S8 (c): IRQ1 uses FP: IRQ0's state goes to IRQ1's frame and comes
    // back from it.
    assert_eq!(r2(0x48), 0x5000_0000, "IRQ1 sees IRQ0's S0");
    assert_eq!(r2(0x4C), 0xFFFF_FFE1);
    assert_eq!(r2(0x50), r2(0x54) + 0x20);
    assert_eq!(s16(0x1C4), fp_h, "IRQ0 S0-S15 in IRQ1's frame");
    assert_eq!(r2(0x204), FPSCR_H, "IRQ0 FPSCR in IRQ1's frame");
    assert_eq!(s16(0x208), fp_h, "IRQ0 S0-S15 restored");
    assert_eq!(r2(0x58), FPSCR_H, "IRQ0 FPSCR restored");
    assert_eq!(s16(0x248), fp_init, "thread S0-S15 after S8");
    assert_eq!(r2(0x5C), FPSCR_THR, "thread FPSCR after S8");

    // S9: IRQ2 tail-chains after IRQ0 with the save still outstanding.
    assert_ne!(r2(0x64) & fpccr::LSPACT, 0, "still pending in IRQ2");
    assert_eq!(r2(0x68), r2(0x60), "FPCAR = IRQ0's (the thread's) frame");
    assert_eq!(r2(0x6C), 0xFFFF_FFE9, "returns to the thread, FType = 0");
    assert_eq!(r2(0x70) & fpccr::LSPACT, 0, "IRQ2's save cleared LSPACT");
    assert_eq!(r2(0x74), FPSCR_THR, "thread FPSCR restored");
    assert_eq!(s16(0x288), fp_init, "thread S0-S15 restored");
}

#[test]
fn debugger_round_trips_sfpa() {
    use mimop::debug::arm_reg::CONTROL;
    use mimop_rp2350::cpu::v7m::debug_regs::{read_debug_register, write_debug_register};
    let mut sys = setup(&[], 0);
    assert!(write_debug_register(state_mut(&mut sys), CONTROL, 0xff));
    assert_eq!(read_debug_register(state(&sys), CONTROL), Some(15));
}
