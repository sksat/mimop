//! Fault step F2 — precise BusFault, UNALIGNED, DIVBYZERO, STKOF and
//! stacking / unstacking faults on the full `Rp2350System`.
//!
//! * `fault_f2.s` (assembly, built at test time): HardFault / BusFault /
//!   UsageFault / SVCall handlers record the stacked frame, EXC_RETURN,
//!   CFSR / HFSR / SHCSR / BFAR / IPSR for: a precise data BusFault with
//!   BFAR, its escalation with BUSFAULTENA = 0, an STM whose third word is
//!   unmapped (nothing stored), an instruction-fetch BusFault (IBUSERR),
//!   LDRD UNALIGNED, UNALIGN_TRP, DIVBYZERO, an instruction STKOF, a
//!   stacking bus error (derived BusFault STKERR, SVCall left pending), an
//!   unstacking bus error (UNSTKERR tail-chained into BusFault) and a
//!   stacking STKOF (derived UsageFault, SP at the limit).
//! * `fault_bfar_c.c` (gcc -O2): a C HardFault handler reading CFSR / BFAR
//!   for a store to unmapped space and skipping the faulting store.
//! * hand-assembled streams (always run): unmodelled-peripheral bus errors
//!   still halt, `HaltBeforeDelivery` for the new causes, lockup on a
//!   HardFault whose own stacking fails.
//!
//! The firmware tests skip when the arm-none-eabi toolchain is missing.

use essiun_rp2350::scs::{cfsr, hfsr, shcsr};
use essiun_rp2350::sysexc::FaultCause;
use essiun_rp2350::system::{CpuCore, FaultPolicy, Rp2350System};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const REC_BASE: u32 = 0x2003_E100;
const CHK: u32 = 0x2003_F000;
const SRAM_END: u32 = 0x2008_2000;
const EXC_RETURN_THREAD_MSP: u32 = 0xFFFF_FFF9;
const T_BIT: u32 = 1 << 24;
const FAULTS_ENA: u32 = shcsr::USGFAULTENA | shcsr::BUSFAULTENA;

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

/// One handler record written by `fault_common` in `fault_f2.s`.
#[derive(Debug)]
#[allow(dead_code)]
struct Record {
    tag: u32,
    pc: u32,
    lr: u32,
    xpsr: u32,
    exc_return: u32,
    cfsr: u32,
    hfsr: u32,
    shcsr: u32,
    bfar: u32,
    ipsr: u32,
    frame: u32,
    action: u32,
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
        bfar: w(32),
        ipsr: w(36),
        frame: w(40),
        action: w(44),
    }
}

#[test]
fn asm_firmware_f2_fault_scenarios() {
    let Some(elf) = essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "fault_f2")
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
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        steps += 1;
        assert!(steps < 10_000, "firmware did not finish");
    }
    assert_eq!(mem(&sys, CHK + 32), 0x600D_600D, "all scenarios ran");
    let initial_sp = 0x2004_0000;

    // --- S1: precise data BusFault, BFAR = the load address.
    let r = record(&sys, 0);
    assert_eq!(r.tag, 5, "{r:x?}");
    assert_eq!(r.pc, at("s1_ldr"), "stacked PC = faulting LDR");
    assert_eq!(r.cfsr, cfsr::PRECISERR | cfsr::BFARVALID);
    assert_eq!(r.bfar, 0x3000_0000);
    assert_eq!(r.hfsr, 0);
    assert_eq!(r.shcsr, FAULTS_ENA | shcsr::BUSFAULTACT);
    assert_eq!(r.ipsr, 5);
    assert_eq!(r.exc_return, EXC_RETURN_THREAD_MSP);

    // --- S2: BUSFAULTENA = 0 → HardFault FORCED, BFAR still latched.
    let r = record(&sys, 1);
    assert_eq!((r.tag, r.pc), (3, at("s2_str")), "{r:x?}");
    assert_eq!(r.cfsr, cfsr::PRECISERR | cfsr::BFARVALID);
    assert_eq!(r.bfar, 0x6000_0004);
    assert_eq!(r.hfsr, hfsr::FORCED);

    // --- S3: STM with its third word unmapped: no partial store, no
    //     writeback; BFAR = the first failing word.
    let r = record(&sys, 2);
    assert_eq!((r.tag, r.pc), (5, at("s3_stm")), "{r:x?}");
    assert_eq!(r.cfsr, cfsr::PRECISERR | cfsr::BFARVALID);
    assert_eq!(r.bfar, SRAM_END);
    assert_eq!(mem(&sys, CHK), SRAM_END - 8, "base not written back");
    assert_eq!(mem(&sys, CHK + 4), 0x5E5E_0001, "first word not stored");
    assert_eq!(mem(&sys, CHK + 8), 0x5E5E_0002, "second word not stored");

    // --- S4: BLX into unmapped space: the fetch faults (IBUSERR, no BFAR).
    let r = record(&sys, 3);
    assert_eq!(r.tag, 5, "{r:x?}");
    assert_eq!(r.pc, 0x3000_0000, "stacked PC = the unfetchable target");
    assert_eq!(r.lr, at("s4_after") | 1, "the BLX retired");
    assert_eq!(r.cfsr, cfsr::IBUSERR);
    assert_eq!(r.xpsr & T_BIT, T_BIT);

    // --- S5: LDRD needs word alignment whatever UNALIGN_TRP says.
    let r = record(&sys, 4);
    assert_eq!((r.tag, r.pc, r.cfsr), (6, at("s5_ldrd"), cfsr::UNALIGNED));

    // --- S6: plain unaligned LDR splits; with UNALIGN_TRP it faults.
    assert_eq!(mem(&sys, CHK + 12), 0x5544_3322, "unaligned LDR result");
    let r = record(&sys, 5);
    assert_eq!((r.tag, r.pc, r.cfsr), (6, at("s6_ldr"), cfsr::UNALIGNED));

    // --- S7: UDIV by zero = 0; SDIV by zero with DIV_0_TRP faults and
    //     leaves Rd alone.
    assert_eq!(mem(&sys, CHK + 16), 0, "UDIV by zero without the trap");
    let r = record(&sys, 6);
    assert_eq!((r.tag, r.pc, r.cfsr), (6, at("s7_sdiv"), cfsr::DIVBYZERO));
    assert_eq!(mem(&sys, CHK + 20), 0x77, "Rd not written");

    // --- S8: PUSH below MSPLIM → STKOF, nothing pushed, SP unchanged.
    let r = record(&sys, 7);
    assert_eq!((r.tag, r.pc, r.cfsr), (6, at("s8_push"), cfsr::STKOF));
    assert_eq!(
        r.frame,
        initial_sp - 32,
        "UsageFault frame exactly at the limit"
    );
    assert_eq!(mem(&sys, CHK + 24), 0, "SP unchanged by the faulting PUSH");

    // --- S9: stacking bus error on SVC → derived BusFault STKERR (no
    //     BFARVALID), MSP = the allocated frame, nothing stored; SVCall
    //     stays pending and is taken once the handler recovers.
    let r = record(&sys, 8);
    assert_eq!(r.tag, 5, "{r:x?}");
    assert_eq!(r.cfsr, cfsr::STKERR);
    assert_eq!(r.hfsr, 0);
    assert_eq!(r.frame, SRAM_END - 16);
    assert_eq!(r.exc_return, EXC_RETURN_THREAD_MSP);
    assert_eq!(
        r.shcsr,
        FAULTS_ENA | shcsr::BUSFAULTACT | shcsr::SVCALLPENDED,
        "SVCall pending"
    );
    assert_eq!(mem(&sys, CHK + 28), 0x5E5E_0009, "no frame word written");
    let r = record(&sys, 9);
    assert_eq!(r.tag, 11, "{r:x?}");
    assert_eq!(r.pc, at("s9_resume"), "pended SVCall taken after recovery");
    assert_eq!(r.cfsr, 0);
    assert_eq!(r.shcsr, FAULTS_ENA | shcsr::SVCALLACT);

    // --- S10: unstacking bus error → UNSTKERR tail-chained into BusFault,
    //     IRQ0 deactivated, same EXC_RETURN, frame (MSP) left in place.
    let r = record(&sys, 10);
    assert_eq!(r.tag, 5, "{r:x?}");
    assert_eq!(r.cfsr, cfsr::UNSTKERR);
    assert_eq!(r.exc_return, EXC_RETURN_THREAD_MSP);
    assert_eq!(r.frame, 0x3000_0000);
    assert_eq!(r.shcsr, FAULTS_ENA | shcsr::BUSFAULTACT);
    assert_eq!(r.ipsr, 5);

    // --- S11: SVC frame below MSPLIM → derived UsageFault STKOF with MSP
    //     at the limit; SVCall taken after recovery.
    let r = record(&sys, 11);
    assert_eq!(r.tag, 6, "{r:x?}");
    assert_eq!(r.cfsr, cfsr::STKOF);
    assert_eq!(r.frame, initial_sp - 16, "MSP set to MSPLIM");
    assert_eq!(
        r.shcsr,
        FAULTS_ENA | shcsr::USGFAULTACT | shcsr::SVCALLPENDED
    );
    let r = record(&sys, 12);
    assert_eq!((r.tag, r.pc), (11, at("s11_resume")), "{r:x?}");

    assert_eq!(record(&sys, 13).tag, 0, "no further exceptions");
    assert!(sys.scs0.active_stack().is_empty(), "back in Thread mode");
    assert_eq!(arm(&sys).reg.sp_main(), initial_sp);
}

#[test]
fn c_hardfault_handler_reads_bfar() {
    let Some(elf) =
        essiun_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "fault_bfar_c")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let sym = symbols(&elf);
    let done = sym["fault_bfar_c_done"];
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    for _ in 0..2_000 {
        if arm(&sys).reg.pc() == done {
            break;
        }
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    assert_eq!(arm(&sys).reg.pc(), done, "firmware did not finish");
    let out = |i: u32| mem(&sys, 0x2003_F800 + 4 * i);
    assert_eq!(out(0), 1, "HardFault taken once");
    assert_eq!(out(1), cfsr::PRECISERR | cfsr::BFARVALID, "CFSR");
    assert_eq!(out(2), 0x7000_0010, "BFAR");
    assert_eq!(out(3), hfsr::FORCED, "HFSR");
    assert_eq!(out(4), 0, "CFSR after W1C");
    assert_eq!(out(5), 0x600D, "execution resumed after the store");
}

// ---------------------------------------------------------------------------
// Hand-assembled streams (always run)
// ---------------------------------------------------------------------------

const CODE: u32 = 0x2000_0000;
const VTOR: u32 = 0x2001_0000;
const STACK: u32 = 0x2004_0000;
const B_DOT: u16 = 0xE7FE;

fn stub(n: u32) -> u32 {
    0x2001_1000 + 16 * n
}

fn load_hws(sys: &mut Rp2350System, addr: u32, hws: &[u16]) {
    let bytes: Vec<u8> = hws.iter().flat_map(|h| h.to_le_bytes()).collect();
    sys.bus.sram_mut().load(addr, &bytes);
}

fn boot(code: &[u16]) -> Rp2350System {
    let mut sys = Rp2350System::new();
    load_hws(&mut sys, CODE, code);
    for n in 2..32u32 {
        sys.bus
            .sram_mut()
            .load(VTOR + 4 * n, &(stub(n) | 1).to_le_bytes());
        load_hws(&mut sys, stub(n), &[B_DOT]);
    }
    sys.scs0.write(0xD08, VTOR);
    let s = arm_mut(&mut sys);
    s.reg.set_pc(CODE);
    s.reg.set_sp_main(STACK);
    sys
}

#[test]
fn unmodelled_peripheral_bus_errors_still_halt() {
    // ldr r1, [r0] with r0 in an unmodelled APB block, and a fetch
    // from XIP beyond the loaded flash image: silicon answers both, so the
    // emulator gap must not be reported to the firmware as a BusFault.
    let mut sys = boot(&[0x6801]);
    sys.scs0.write(0xD24, FAULTS_ENA);
    arm_mut(&mut sys).reg.r[0] = 0x400a_4000;
    assert!(!sys.step_one());
    let reason = sys.halt_reason().unwrap();
    assert!(reason.contains("Unmapped"), "{reason}");
    assert!(sys.lockup().is_none());
    assert_eq!(sys.scs0.cfsr(), 0);
    assert_eq!(sys.scs0.vectactive(), 0);

    let mut sys = boot(&[0x4700]); // bx r0
    sys.scs0.write(0xD24, FAULTS_ENA);
    arm_mut(&mut sys).reg.r[0] = 0x1070_0001;
    assert!(sys.step_one());
    assert!(!sys.step_one());
    let reason = sys.halt_reason().unwrap();
    assert!(reason.contains("FetchError"), "{reason}");
    assert_eq!(sys.scs0.cfsr(), 0);
}

#[test]
fn halt_before_delivery_covers_the_f2_causes() {
    for (code, setup, name) in [
        (&[0x6801u16][..], 0x3000_0000u32, "precise BusFault"),
        (&[0xE9D0, 0x2300][..], 0x2000_1002, "UNALIGNED"),
    ] {
        let mut sys = boot(code);
        sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        arm_mut(&mut sys).reg.r[0] = setup;
        assert!(!sys.step_one(), "{name}");
        assert!(
            sys.halt_reason().unwrap().contains("cpu error"),
            "{name}: {:?}",
            sys.halt_reason()
        );
        assert_eq!(sys.scs0.cfsr(), 0, "{name}: nothing delivered");
        assert_eq!(sys.scs0.bfar(), 0, "{name}");
        assert_eq!(arm(&sys).reg.pc(), CODE, "{name}");
    }
    // Exception return that cannot unstack: halts before UNSTKERR.
    // Handler-mode `bx lr` with MSP on unmapped space.
    let mut sys = boot(&[0x4770]);
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    sys.scs0.push_active(11);
    {
        let s = arm_mut(&mut sys);
        s.reg.set_mode(essiun_rp2350::cpu::ExecMode::Handler);
        s.reg.exception_number = 11;
        s.reg.set_lr(EXC_RETURN_THREAD_MSP);
        s.reg.set_sp_main(0x3000_0000);
    }
    assert!(!sys.step_one());
    assert!(
        sys.halt_reason()
            .unwrap()
            .contains("exception_return bus error"),
        "{:?}",
        sys.halt_reason()
    );
    assert_eq!(sys.scs0.cfsr(), 0);
}

#[test]
fn deliver_unstacking_fault_on_the_full_system() {
    let mut sys = boot(&[0x4770]); // bx lr (Handler mode, SVCall active)
    sys.scs0.push_active(11);
    {
        let s = arm_mut(&mut sys);
        s.reg.set_mode(essiun_rp2350::cpu::ExecMode::Handler);
        s.reg.exception_number = 11;
        s.reg.set_lr(EXC_RETURN_THREAD_MSP);
        s.reg.set_sp_main(0x3000_0000);
    }
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(sys.scs0.cfsr(), cfsr::UNSTKERR);
    assert_eq!(sys.scs0.hfsr(), hfsr::FORCED);
    assert_eq!(sys.scs0.active_stack(), &[3]);
    assert!(sys.event_register(0));
    assert!(!sys.event_register(1));
    let s = arm(&sys);
    assert_eq!(s.reg.pc(), stub(3));
    assert_eq!(s.reg.lr(), EXC_RETURN_THREAD_MSP);
    assert_eq!(s.reg.sp_main(), 0x3000_0000);
}

#[test]
fn hardfault_whose_stacking_fails_locks_up() {
    // mov sp, r0 (unmapped) ; udf #0 → HardFault (UsageFault and
    // BusFault disabled) → its frame cannot be stacked → lockup.
    let mut sys = boot(&[0x4685, 0xDE00]);
    arm_mut(&mut sys).reg.r[0] = 0x3000_0100;
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert!(!sys.step_one());
    assert!(!sys.event_register(0));
    let lockup = sys.lockup().expect("lockup");
    assert!(
        matches!(lockup.cause, FaultCause::StackingBus { exception: 3, .. }),
        "{lockup}"
    );
    assert_eq!(lockup.pc, CODE + 2);
    assert_eq!(sys.scs0.cfsr(), cfsr::UNDEFINSTR | cfsr::STKERR);
    assert_eq!(sys.scs0.hfsr(), hfsr::FORCED);
    assert_eq!(arm(&sys).reg.sp_main(), 0x3000_0100, "nothing committed");
    assert!(sys.halt_reason().unwrap().contains("STKERR"));
}

#[test]
fn precise_busfault_halt_reason_in_handler_reports_bfar() {
    // ldr r1, [r0] → HardFault (escalated) whose handler is `bkpt #0`.
    let mut sys = boot(&[0x6801]);
    load_hws(&mut sys, 0x2001_2000, &[0xBE00]);
    sys.bus
        .sram_mut()
        .load(VTOR + 12, &(0x2001_2000u32 | 1).to_le_bytes());
    arm_mut(&mut sys).reg.r[0] = 0x3000_0040;
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert!(!sys.step_one());
    let reason = sys.halt_reason().unwrap();
    assert!(reason.contains("BFAR=0x30000040"), "{reason}");
}

#[test]
fn irq_entry_stacking_failure_is_derived_or_halts_before_delivery() {
    for policy in [FaultPolicy::Deliver, FaultPolicy::HaltBeforeDelivery] {
        let mut sys = boot(&[B_DOT]);
        sys.set_fault_policy(policy);
        sys.nvic0.write_reg(0x100, 1);
        sys.nvic0.set_pending(0);
        arm_mut(&mut sys).reg.set_sp_main(0x3000_0100);
        sys.step_one();
        match policy {
            FaultPolicy::Deliver => {
                // BusFault disabled → derived HardFault (FORCED) outranks
                // IRQ0, which stays pending; nothing is stacked.
                assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
                assert_eq!(sys.scs0.cfsr(), cfsr::STKERR);
                assert_eq!(sys.scs0.hfsr(), hfsr::FORCED);
                assert_eq!(sys.scs0.active_stack(), &[3]);
                assert!(sys.nvic0.is_pending(0));
                let s = arm(&sys);
                assert_eq!(s.reg.pc(), stub(3));
                assert_eq!(s.reg.sp_main(), 0x3000_0100 - 32, "frame allocated");
                assert_eq!(s.reg.lr(), EXC_RETURN_THREAD_MSP);
            }
            FaultPolicy::HaltBeforeDelivery => {
                assert!(sys.is_halted());
                let lockup = sys.lockup().expect("halted with the stacking cause");
                assert!(
                    matches!(lockup.cause, FaultCause::StackingBus { exception: 16, .. }),
                    "{lockup}"
                );
                assert_eq!(sys.scs0.cfsr(), 0, "nothing delivered or latched");
                assert!(sys.scs0.active_stack().is_empty());
                assert_eq!(arm(&sys).reg.sp_main(), 0x3000_0100);
            }
        }
    }
}

#[test]
fn stack_in_space_silicon_answers_halts_instead_of_stkerr_or_unstkerr() {
    // The stack in the XIP window (a bus slave exists on RP2350, but the
    // emulator's exception bus view cannot write it): an emulator gap, not a
    // firmware BusFault — same attribution as a data access there.
    let mut sys = boot(&[B_DOT]);
    sys.scs0.write(0xD24, FAULTS_ENA);
    sys.nvic0.write_reg(0x100, 1);
    sys.nvic0.set_pending(0);
    arm_mut(&mut sys).reg.set_sp_main(0x1000_0100);
    sys.step_one();
    assert!(sys.is_halted());
    assert_eq!(sys.scs0.cfsr(), 0, "no STKERR latched");
    assert!(sys.scs0.active_stack().is_empty());
    assert!(sys.nvic0.is_pending(0));
    assert_eq!(arm(&sys).reg.sp_main(), 0x1000_0100);

    let mut sys = boot(&[0x4770]); // bx lr (Handler mode, SVCall active)
    sys.scs0.write(0xD24, FAULTS_ENA);
    sys.scs0.push_active(11);
    {
        let s = arm_mut(&mut sys);
        s.reg.set_mode(essiun_rp2350::cpu::ExecMode::Handler);
        s.reg.exception_number = 11;
        s.reg.set_lr(EXC_RETURN_THREAD_MSP);
        s.reg.set_sp_main(0x1070_0000); // XIP beyond the flash image
    }
    assert!(!sys.step_one());
    assert!(
        sys.halt_reason()
            .unwrap()
            .contains("exception_return bus error"),
        "{:?}",
        sys.halt_reason()
    );
    assert_eq!(sys.scs0.cfsr(), 0, "no UNSTKERR latched");
    assert_eq!(sys.scs0.active_stack(), &[11]);
}
