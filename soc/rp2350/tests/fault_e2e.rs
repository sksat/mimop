//! Fault step F1 — synchronous fault delivery on the full `Rp2350System`.
//!
//! * `fault_f1.s` (assembly, built at test time): UsageFault / HardFault /
//!   SVCall handlers read the stacked frame, CFSR / HFSR / SHCSR / IPSR /
//!   ICSR and EXC_RETURN; scenarios cover a direct UsageFault, escalation
//!   with USGFAULTENA = 0, INVSTATE from BX / BLX / POP {PC} (no partial
//!   retire), NOCP, SVC from Thread and Handler mode against SHPR2, PRIMASK
//!   escalation, and a lockup when the HardFault handler itself faults.
//! * `fault_c.c` (gcc -O2): a C HardFault handler reading CFSR / UFSR /
//!   HFSR and W1C-clearing them with word and halfword stores.
//! * hand-assembled streams (always run): dual-core isolation, FAULTMASK
//!   lockup, `FaultPolicy::HaltBeforeDelivery`, CFSR sub-word W1C, the
//!   INVSTATE stacked-PC convention and EPSR.T through exception return.
//!
//! The firmware tests skip when the arm-none-eabi toolchain is missing.

use essiun_rp2350::scs::{cfsr, hfsr, shcsr};
use essiun_rp2350::sysexc::FaultCause;
use essiun_rp2350::system::{CpuCore, FaultPolicy, Rp2350System};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const REC_BASE: u32 = 0x2003_E100;
const CHK: u32 = 0x2003_F000;
const EXC_RETURN_THREAD_MSP: u32 = 0xFFFF_FFF9;
const EXC_RETURN_HANDLER_MSP: u32 = 0xFFFF_FFF1;
const T_BIT: u32 = 1 << 24;

fn arm(sys: &Rp2350System) -> &essiun_rp2350::cpu::CpuState {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn arm_mut(sys: &mut Rp2350System) -> &mut essiun_rp2350::cpu::CpuState {
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn mem(sys: &Rp2350System, addr: u32) -> u32 {
    sys.bus.sram().read32(addr).expect("SRAM address")
}

fn symbols(elf: &[u8]) -> HashMap<String, u32> {
    let file = object::File::parse(elf).expect("ELF parse");
    file.symbols()
        .filter_map(|s| Some((s.name().ok()?.to_string(), s.address() as u32 & !1)))
        .collect()
}

/// One handler record written by `fault_common` in `fault_f1.s`.
#[derive(Debug)]
struct Record {
    tag: u32,
    pc: u32,
    lr: u32,
    xpsr: u32,
    exc_return: u32,
    cfsr: u32,
    hfsr: u32,
    shcsr: u32,
    ipsr: u32,
    icsr: u32,
}

fn record(sys: &Rp2350System, i: u32) -> Record {
    let b = REC_BASE + 48 * i;
    let w = |o: u32| mem(sys, b + o);
    Record {
        tag: w(0),
        pc: w(4),
        lr: w(8),
        xpsr: w(12),
        exc_return: w(16),
        cfsr: w(20),
        hfsr: w(24),
        shcsr: w(28),
        ipsr: w(32),
        icsr: w(36),
    }
}

#[test]
fn asm_firmware_fault_scenarios() {
    let Some(elf) = essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "fault_f1")
    else {
        eprintln!("skipping: arm-none-eabi toolchain not available");
        return;
    };
    let sym = symbols(&elf);
    let at = |name: &str| *sym.get(name).unwrap_or_else(|| panic!("symbol {name}"));

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let mut steps = 0;
    while sys.step_one() {
        steps += 1;
        assert!(steps < 5_000, "firmware did not lock up");
    }
    assert_eq!(mem(&sys, CHK + 12), 0x600D_600D, "all scenarios ran");

    // --- S1: UsageFault taken directly (USGFAULTENA = 1).
    let r = record(&sys, 0);
    assert_eq!(r.tag, 6, "{r:x?}");
    assert_eq!(r.pc, at("s1_udf"), "stacked PC = faulting UDF");
    assert_eq!(r.xpsr & T_BIT, T_BIT);
    assert_eq!(r.xpsr & 0x1FF, 0, "stacked IPSR = Thread");
    assert_eq!(r.exc_return, EXC_RETURN_THREAD_MSP);
    assert_eq!(r.cfsr, cfsr::UNDEFINSTR);
    assert_eq!(r.hfsr, 0);
    assert_eq!(r.shcsr, shcsr::USGFAULTENA | shcsr::USGFAULTACT);
    assert_eq!(r.ipsr, 6);
    assert_eq!(r.icsr & 0x1FF, 6, "ICSR.VECTACTIVE");

    // --- S2: USGFAULTENA = 0 → HardFault, HFSR.FORCED, CFSR cause kept.
    let r = record(&sys, 1);
    assert_eq!(r.tag, 3, "{r:x?}");
    assert_eq!(r.pc, at("s2_udf"));
    assert_eq!(r.cfsr, cfsr::UNDEFINSTR);
    assert_eq!(r.hfsr, hfsr::FORCED);
    assert_eq!(r.shcsr, shcsr::HARDFAULTACT);
    assert_eq!(r.ipsr, 3);

    // --- S3/S4/S5: INVSTATE, stacked PC = the branch / POP itself.
    for (i, label) in [(2, "s3_bx"), (3, "s4_blx"), (4, "s5_pop")] {
        let r = record(&sys, i);
        assert_eq!(r.tag, 6, "{label}: {r:x?}");
        assert_eq!(r.pc, at(label), "{label}");
        assert_eq!(r.cfsr, cfsr::INVSTATE, "{label}");
        assert_eq!(r.hfsr, 0, "{label}");
    }
    assert_eq!(record(&sys, 3).lr, 0x5A5A_5A5B, "BLX did not write LR");
    assert_eq!(mem(&sys, CHK), 0x5A5A_5A5B, "LR after the skipped BLX");
    assert_eq!(mem(&sys, CHK + 4), 0x11, "POP did not load R4");
    assert_eq!(mem(&sys, CHK + 8), 0, "POP did not move SP");

    // --- S6: NOCP (CPACR = 0); the FP context was never activated.
    let r = record(&sys, 5);
    assert_eq!((r.tag, r.pc, r.cfsr), (6, at("s6_vadd"), cfsr::NOCP));
    assert_eq!(r.exc_return, EXC_RETURN_THREAD_MSP, "basic frame, FPCA = 0");

    // --- S7: SVC from Thread mode; stacked PC = next instruction.
    let r = record(&sys, 6);
    assert_eq!(r.tag, 11, "{r:x?}");
    assert_eq!(r.pc, at("s7_svc") + 2);
    assert_eq!((r.cfsr, r.hfsr), (0, 0));
    assert_eq!(r.exc_return, EXC_RETURN_THREAD_MSP);
    assert_eq!(r.shcsr, shcsr::USGFAULTENA | shcsr::SVCALLACT);
    assert_eq!(r.ipsr, 11);

    // --- S8: PRIMASK blocks the (priority 0) UsageFault → HardFault.
    let r = record(&sys, 7);
    assert_eq!((r.tag, r.pc), (3, at("s8_udf")));
    assert_eq!((r.cfsr, r.hfsr), (cfsr::UNDEFINSTR, hfsr::FORCED));

    // --- S9a: SVC in IRQ0 (prio 0x40) with SVCall at 0x80 → HardFault.
    let r = record(&sys, 8);
    assert_eq!(r.tag, 3, "{r:x?}");
    assert_eq!(r.pc, at("s9_svc1") + 2, "SVC retired before escalation");
    assert_eq!((r.cfsr, r.hfsr), (0, hfsr::FORCED));
    assert_eq!(r.exc_return, EXC_RETURN_HANDLER_MSP);
    assert_eq!(r.xpsr & 0x1FF, 16, "preempted context = IRQ0");
    assert_eq!(r.icsr & 0x1FF, 3);

    // --- S9b: SVCall raised to 0x20 → nests inside IRQ0.
    let r = record(&sys, 9);
    assert_eq!(r.tag, 11, "{r:x?}");
    assert_eq!(r.pc, at("s9_svc2") + 2);
    assert_eq!(r.exc_return, EXC_RETURN_HANDLER_MSP);
    assert_eq!(r.xpsr & 0x1FF, 16);
    assert_eq!(r.shcsr, shcsr::USGFAULTENA | shcsr::SVCALLACT);
    assert_eq!(r.ipsr, 11);

    // No eleventh record: the S10 HardFault handler faulted first.
    assert_eq!(record(&sys, 10).tag, 0);

    // --- S10: UDF inside HardFault → lockup with a structured reason.
    let lockup = sys.lockup().expect("lockup").clone();
    assert_eq!(lockup.core, 0);
    assert_eq!(lockup.active_exception, 3);
    assert_eq!(lockup.cause, FaultCause::UndefInstr);
    assert_eq!(lockup.pc, at("hf_again_udf"));
    let reason = sys.halt_reason().unwrap();
    assert!(
        reason.contains("lockup") && reason.contains("HardFault"),
        "{reason}"
    );
    assert_eq!(sys.scs0.cfsr(), cfsr::UNDEFINSTR);
    assert_eq!(sys.scs0.hfsr(), hfsr::FORCED);
    assert_eq!(sys.scs0.active_stack(), &[3]);
    assert_eq!(arm(&sys).reg.pc, at("hf_again_udf"), "lockup PC");
}

#[test]
fn c_hardfault_handler_reads_and_clears_cfsr() {
    let Some(elf) = essiun_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "fault_c")
    else {
        eprintln!("skipping: arm-none-eabi toolchain not available");
        return;
    };
    let sym = symbols(&elf);
    let done = sym["fault_c_done"];
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    for _ in 0..2_000 {
        if arm(&sys).reg.pc == done {
            break;
        }
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    assert_eq!(arm(&sys).reg.pc, done, "firmware did not finish");
    let out = |i: u32| mem(&sys, 0x2003_F800 + 4 * i);
    assert_eq!(out(0), 1, "HardFault taken once");
    assert_eq!(out(1), cfsr::UNDEFINSTR, "CFSR");
    assert_eq!(out(2), cfsr::UNDEFINSTR >> 16, "UFSR halfword view");
    assert_eq!(out(3), hfsr::FORCED, "HFSR");
    assert_eq!(out(4), out(8), "stacked PC = the UDF");
    assert_eq!(out(4), sym["fault_here"]);
    assert_eq!((out(5), out(6)), (0, 0), "W1C cleared CFSR/HFSR");
    assert_eq!(out(7), 0x600D, "execution resumed after the UDF");
    assert!(sys.scs0.active_stack().is_empty(), "returned to Thread");
}

// ---------------------------------------------------------------------------
// Hand-assembled streams (always run)
// ---------------------------------------------------------------------------

const CODE: u32 = 0x2000_0000;
const VTOR: u32 = 0x2001_0000;
const STACK: u32 = 0x2004_0000;
const B_DOT: u16 = 0xE7FE;
const UDF0: u16 = 0xDE00;

/// Handler stub address for exception `n`: a `B .` at `0x2001_1000 + 16n`.
fn stub(n: u32) -> u32 {
    0x2001_1000 + 16 * n
}

fn load_hws(sys: &mut Rp2350System, addr: u32, hws: &[u16]) {
    let bytes: Vec<u8> = hws.iter().flat_map(|h| h.to_le_bytes()).collect();
    sys.bus.sram_mut().load(addr, &bytes);
}

/// Vector table at VTOR with `B .` stubs for every exception 2..=31.
fn install_vectors(sys: &mut Rp2350System) {
    for n in 2..32u32 {
        sys.bus
            .sram_mut()
            .load(VTOR + 4 * n, &(stub(n) | 1).to_le_bytes());
        load_hws(sys, stub(n), &[B_DOT]);
    }
}

fn boot(code: &[u16]) -> Rp2350System {
    let mut sys = Rp2350System::new();
    load_hws(&mut sys, CODE, code);
    install_vectors(&mut sys);
    sys.scs0.write(0xD08, VTOR);
    let s = arm_mut(&mut sys);
    s.reg.pc = CODE;
    s.reg.sp_main = STACK;
    sys
}

#[test]
fn fault_on_core1_does_not_touch_core0_fault_state() {
    let mut sys = boot(&[B_DOT]);
    let core1_entry = 0x2000_0100;
    load_hws(&mut sys, core1_entry, &[UDF0, B_DOT]);
    sys.launch_core1(core1_entry | 1, 0x2003_0000, VTOR);
    for _ in 0..4 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    // core1: UNDEFINSTR escalated to its HardFault handler.
    assert_eq!(sys.scs1.cfsr(), cfsr::UNDEFINSTR);
    assert_eq!(sys.scs1.hfsr(), hfsr::FORCED);
    assert_eq!(sys.scs1.vectactive(), 3);
    let CpuCore::Arm(c1) = &sys.core1 else {
        unreachable!()
    };
    assert_eq!(c1.reg.pc, stub(3));
    assert_eq!(mem(&sys, c1.reg.sp_main + 24), core1_entry);
    // core0: untouched.
    assert_eq!(sys.scs0.cfsr(), 0);
    assert_eq!(sys.scs0.hfsr(), 0);
    assert_eq!(sys.scs0.vectactive(), 0);
    assert_eq!(sys.scs0.shcsr(), 0);
    assert_eq!(arm(&sys).reg.pc, CODE);
    assert_eq!(arm(&sys).reg.sp_main, STACK);
}

#[test]
fn faultmask_turns_a_thread_fault_into_lockup() {
    // cpsid f ; udf #0
    let mut sys = boot(&[0xB671, UDF0, B_DOT]);
    sys.scs0.write(0xD24, shcsr::USGFAULTENA);
    assert!(sys.step_one());
    assert!(arm(&sys).reg.faultmask);
    assert!(!sys.step_one(), "a fault at priority -1 locks up");
    let lockup = sys.lockup().unwrap();
    assert_eq!(lockup.active_exception, 0, "Thread mode");
    assert_eq!(lockup.cause, FaultCause::UndefInstr);
    assert_eq!(lockup.pc, CODE + 2);
    assert_eq!(arm(&sys).reg.sp_main, STACK, "nothing stacked");
    assert_eq!(sys.scs0.cfsr(), cfsr::UNDEFINSTR);
    assert!(sys.halt_reason().unwrap().contains("Thread mode"));
}

#[test]
fn halt_before_delivery_keeps_the_raw_cpu_error() {
    let mut sys = boot(&[UDF0]);
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    assert!(!sys.step_one());
    let reason = sys.halt_reason().unwrap();
    assert!(reason.contains("UndefinedInstruction"), "{reason}");
    assert!(sys.lockup().is_none());
    assert_eq!(sys.scs0.cfsr(), 0, "nothing delivered");
    assert_eq!(arm(&sys).reg.pc, CODE);
}

#[test]
fn emulator_stops_still_halt_under_deliver() {
    // bkpt #0 is a debug stop, not an architectural fault.
    let mut sys = boot(&[0xBE00]);
    assert!(!sys.step_one());
    assert!(sys.halt_reason().unwrap().contains("Breakpoint"));
    assert!(sys.lockup().is_none());
    assert_eq!(sys.scs0.vectactive(), 0);
}

#[test]
fn usage_fault_handler_return_resumes_at_stacked_pc() {
    // udf #0 ; movs r0, #7 ; b .    with a UsageFault handler that adds 2
    // to the stacked PC and returns:
    //   ldr r1, [sp, #24] ; adds r1, #2 ; str r1, [sp, #24] ; bx lr
    let mut sys = boot(&[UDF0, 0x2007, B_DOT]);
    let handler = 0x2001_2000;
    load_hws(&mut sys, handler, &[0x9906, 0x3102, 0x9106, 0x4770]);
    sys.bus
        .sram_mut()
        .load(VTOR + 4 * 6, &(handler | 1).to_le_bytes());
    sys.scs0.write(0xD24, shcsr::USGFAULTENA);
    for _ in 0..6 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    let s = arm(&sys);
    assert_eq!(s.reg.r[0], 7, "resumed after the UDF");
    assert_eq!(s.reg.pc, CODE + 4);
    assert_eq!(s.reg.sp_main, STACK, "frame popped");
    assert!(sys.scs0.active_stack().is_empty());
    assert_eq!(sys.scs0.shcsr(), shcsr::USGFAULTENA, "USGFAULTACT cleared");
    assert_eq!(sys.scs0.cfsr(), cfsr::UNDEFINSTR, "sticky until W1C");
}

#[test]
fn stacked_t_clear_faults_on_return() {
    // An SVCall handler that clears the stacked T bit before returning:
    // the returned-to instruction raises INVSTATE (UsageFault disabled →
    // HardFault) with stacked PC = that instruction.
    //   ldr r1, [sp, #28] ; bic r1, r1, #0x01000000 ; str r1, [sp, #28]
    //   bx lr
    let mut sys = boot(&[0xDF00, 0x2007, B_DOT]); // svc #0 ; movs r0, #7
    let handler = 0x2001_2000;
    load_hws(&mut sys, handler, &[0x9907, 0xF021, 0x7180, 0x9107, 0x4770]);
    sys.bus
        .sram_mut()
        .load(VTOR + 4 * 11, &(handler | 1).to_le_bytes());
    for _ in 0..8 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    assert_eq!(sys.scs0.cfsr(), cfsr::INVSTATE);
    assert_eq!(sys.scs0.hfsr(), hfsr::FORCED);
    assert_eq!(sys.scs0.vectactive(), 3);
    let s = arm(&sys);
    assert_eq!(s.reg.pc, stub(3));
    assert_eq!(
        mem(&sys, s.reg.sp_main + 24),
        CODE + 2,
        "the MOVS after SVC"
    );
    assert_eq!(mem(&sys, s.reg.sp_main + 28) & T_BIT, 0, "stacked T = 0");
    assert_eq!(s.reg.r[0], 0, "the MOVS never executed");
}

#[test]
fn cfsr_sub_word_w1c_clears_only_its_lane() {
    // strh r1, [r0] (UFSR) ; strb r2, [r3] (BFSR) ; ldrh r4, [r0] ; b .
    let mut sys = boot(&[0x8001, 0x701A, 0x8804, B_DOT]);
    sys.scs0
        .latch_cfsr(cfsr::UNDEFINSTR | cfsr::INVSTATE | cfsr::PRECISERR | cfsr::IACCVIOL);
    {
        let s = arm_mut(&mut sys);
        s.reg.r[0] = 0xE000_ED2A;
        s.reg.r[1] = 0x0001; // UNDEFINSTR
        s.reg.r[2] = 0x02; // PRECISERR (CFSR bit 9)
        s.reg.r[3] = 0xE000_ED29;
    }
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(
        sys.scs0.cfsr(),
        cfsr::INVSTATE | cfsr::PRECISERR | cfsr::IACCVIOL
    );
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(sys.scs0.cfsr(), cfsr::INVSTATE | cfsr::IACCVIOL);
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(
        arm(&sys).reg.r[4],
        cfsr::INVSTATE >> 16,
        "UFSR halfword read"
    );
}
