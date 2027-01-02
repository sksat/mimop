//! Phase R-4 coproc Step 2 — redundancy coprocessor (RCP, CP7) end to end
//! on the full `Rp2350System`.
//!
//! * short instruction streams loaded straight into SRAM (always run). Their
//!   halfwords come from `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` on the
//!   mnemonic in the adjacent comment;
//! * `rcp_ops.S` — crt0 bring-up plus every non-faulting RCP assertion
//!   (built at test time, skipped when the toolchain is missing).

use mimop_rp2350::cpu::CpuState;
use mimop_rp2350::cpu::rcp::{RCP_FALSE, RCP_TRUE, RcpCoreState, prng_output, prng_step};
use mimop_rp2350::system::{CpuCore, FaultPolicy, Rp2350System};

const CODE_BASE: u32 = 0x2000_0000;
const STACK_TOP: u32 = 0x2008_0000;
const CORE1_BASE: u32 = 0x2000_1000;
const DONE: u32 = 0x600D_600D;

// movw r0, #0xED88 ; movt r0, #0xE000  → r0 = &CPACR
const R0_EQ_CPACR: [u16; 4] = [0xF64E, 0x5088, 0xF2CE, 0x0000];
const MOV_R1_CP7_FULL: [u16; 2] = [0xF44F, 0x4140]; // mov.w r1, #0xC000
const STR_R1_R0: [u16; 1] = [0x6001]; // str r1, [r0, #0]
const MRC_P7_STATUS_APSR: [u16; 2] = [0xEE30, 0xF710]; // mrc p7, #1, APSR_nzcv, c0, c0, #0
const BMI_PLUS_8: [u16; 1] = [0xD404]; // bmi.n (+8 → past the salt writes + sev)
const MCRR_SALT0_R0_R0: [u16; 2] = [0xEC40, 0x0780]; // mcrr p7, #8, r0, r0, c0
const MCRR_SALT1_R0_R0: [u16; 2] = [0xEC40, 0x0781]; // mcrr p7, #8, r0, r0, c1
const MCRR_SALT0_R1_R2: [u16; 2] = [0xEC42, 0x1780]; // mcrr p7, #8, r1, r2, c0
const MCRR_SALT1_R1_R2: [u16; 2] = [0xEC42, 0x1781]; // mcrr p7, #8, r1, r2, c1
const SEV: [u16; 1] = [0xBF40]; // sev
const B_DOT: [u16; 1] = [0xE7FE]; // b .
const MRC_P7_STATUS_R3: [u16; 2] = [0xEE30, 0x3710]; // mrc p7, #1, r3, c0, c0, #0
const MCR_BTRUE_R2: [u16; 2] = [0xEE40, 0x2710]; // mcr p7, #2, r2, c0, c0, #0
const CDP_PANIC: [u16; 2] = [0xEE00, 0x0720]; // cdp p7, #0, c0, c0, c0, #1
const MCR_COUNT_CHECK_0X42: [u16; 2] = [0xEEA4, 0x0732]; // mcr p7, #5, r0, c4, c2, #1
const MRC_CANARY_GET_0X42_R4: [u16; 2] = [0xEE14, 0x4732]; // mrc p7, #0, r4, c4, c2, #1
const MOV_R2_FALSE: [u16; 2] = [0xF04F, 0x12C3]; // mov.w r2, #0x00c300c3

/// crt0.S RCP bring-up (pico-sdk `pico_crt0/crt0.S`): CPACR.CP7 = full,
/// status → APSR_nzcv, `bmi` over the salt writes if already valid.
fn crt0_rcp_init() -> Vec<u16> {
    program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP7_FULL,
        &STR_R1_R0,
        &MRC_P7_STATUS_APSR,
        &BMI_PLUS_8,
        &MCRR_SALT0_R0_R0,
        &MCRR_SALT1_R0_R0,
        &SEV,
    ])
}

fn program(parts: &[&[u16]]) -> Vec<u16> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

fn load(sys: &mut Rp2350System, base: u32, hws: &[u16]) {
    let bytes: Vec<u8> = hws.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    sys.bus.sram_mut().load(base, &bytes);
}

fn boot(hws: &[u16]) -> Rp2350System {
    let mut sys = Rp2350System::new();
    load(&mut sys, CODE_BASE, hws);
    let s = core0(&mut sys);
    s.reg.set_pc(CODE_BASE);
    s.reg.set_sp_main(STACK_TOP);
    sys
}

/// [`boot`] with `FaultPolicy::HaltBeforeDelivery`: an RCP fault halts with
/// the raw `CoprocessorFault { kind }` instead of pending NMI (pre-F3 behaviour).
fn boot_halting(hws: &[u16]) -> Rp2350System {
    let mut sys = boot(hws);
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    sys
}

fn core0(sys: &mut Rp2350System) -> &mut CpuState {
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn core1(sys: &mut Rp2350System) -> &mut CpuState {
    let CpuCore::Arm(state) = &mut sys.core1 else {
        unreachable!("core1 is ARM")
    };
    state
}

/// Step core 0 until PC == `park` or the system halts.
fn run_to(sys: &mut Rp2350System, park: u32) {
    for _ in 0..4096 {
        if core0(sys).reg.pc() == park || !sys.step_one() {
            return;
        }
    }
    panic!("did not reach {park:#x}");
}

/// Independent transcription of the §3.6.3.5 canary prose.
fn canary_prose(salt: u64, tag: u8) -> u32 {
    let sb = |n: u32| (salt >> (8 * n)) as u8;
    u32::from_be_bytes([
        sb(2) ^ tag,
        sb(1) ^ (sb(4) & !tag),
        sb(0) ^ (sb(3) & tag),
        0,
    ])
}

#[test]
fn reset_state_has_both_salts_invalid() {
    let sys = Rp2350System::new();
    assert_eq!(sys.rcp.cores, [RcpCoreState::default(); 2]);
}

#[test]
fn crt0_sequence_salts_both_cores_then_skips_on_reentry() {
    let init = crt0_rcp_init();
    let park = CODE_BASE + 2 * init.len() as u32;
    let mut sys = boot(&program(&[&init, &B_DOT]));
    run_to(&mut sys, park);
    assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    // r0 = &CPACR is both salt halves.
    let salt = 0xE000_ED88_E000_ED88u64;
    for (core, c) in sys.rcp.cores.iter().enumerate() {
        assert!(c.salt_valid, "core{core}");
        assert_eq!(c.salt, salt);
    }
    // Salt invalid at the status read → N clear (bmi not taken).
    assert!(!core0(&mut sys).apsr.n);
    // Core 1's PRNG is seeded and untouched; core 0's stepped once (the
    // delayed core-1 salt write issued with core 0 already valid).
    assert_eq!(sys.rcp.cores[1].prng, (salt >> 40) as u32);
    assert_eq!(sys.rcp.cores[0].prng, prng_step((salt >> 40) as u32));

    // Re-enter crt0 without reset (debugger re-run): status is TRUE →
    // N and C set → bmi skips the salt writes → no double-init fault.
    let s = core0(&mut sys);
    s.reg.set_pc(CODE_BASE);
    s.apsr.z = true;
    s.apsr.v = true;
    run_to(&mut sys, park);
    assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    let s = core0(&mut sys);
    assert_eq!(
        (s.apsr.n, s.apsr.z, s.apsr.c, s.apsr.v),
        (true, false, true, false)
    );
    assert_eq!(s.reg.pc(), park);
}

#[test]
fn canary_status_reads_true_false_patterns() {
    let init = crt0_rcp_init();
    let prog = program(&[&MRC_P7_STATUS_R3, &init, &MRC_P7_STATUS_R3, &B_DOT]);
    let park = CODE_BASE + 2 * (prog.len() as u32 - 1);
    let mut sys = boot(&prog);
    // CPACR.CP7 is off at reset: the first status read would NOCP, so
    // run the status read after enabling CP7 by hand.
    sys.scs0.write(0xD88, 0xC000);
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(core0(&mut sys).reg.r[3], RCP_FALSE);
    run_to(&mut sys, park);
    assert_eq!(core0(&mut sys).reg.r[3], RCP_TRUE);
}

#[test]
fn cp7_disabled_is_no_coprocessor_even_with_salt_invalid() {
    let mut sys = boot(&program(&[&MCR_COUNT_CHECK_0X42, &B_DOT]));
    // NOCP UsageFault (escalated to HardFault: UsageFault is disabled at
    // reset) rather than an RCP fault: the access check comes first.
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(sys.scs0.cfsr(), mimop_rp2350::scs::cfsr::NOCP);
    assert_eq!(sys.scs0.vectactive(), 3, "HardFault taken");
    let sp = core0(&mut sys).reg.sp_main();
    assert_eq!(
        sys.bus.sram().read32(sp + 24),
        Some(CODE_BASE),
        "stacked PC = the faulting MCR"
    );
}

/// Run `init` (crt0), then `tail`; expect a halt on the first `tail`
/// instruction with the given fault kind text.
fn wait_for_fault_check(sys: &mut Rp2350System, pc: u32) {
    // RP2350 §3.6.3.6 delays the opcode phase, before the assertion.
    let n = prng_output(sys.rcp.cores[0].prng) & 127;
    for _ in 0..n {
        assert!(sys.step_one());
        assert_eq!(core0(sys).reg.pc(), pc);
        assert!(sys.rcp.fault.is_none());
    }
}

fn expect_fault_after_init(tail: &[u16], kind: &str) {
    let init = crt0_rcp_init();
    let fault_pc = CODE_BASE + 2 * init.len() as u32;
    let mut sys = boot_halting(&program(&[&init, tail, &B_DOT]));
    run_to(&mut sys, fault_pc);
    wait_for_fault_check(&mut sys, fault_pc);
    // Architectural + RCP state just before the faulting instruction.
    let before = core0(&mut sys).clone();
    let rcp_before = sys.rcp.cores;
    assert!(!sys.step_one(), "expected an RCP fault ({kind})");
    assert!(sys.is_halted(), "expected an RCP fault ({kind})");
    let reason = sys.halt_reason().unwrap();
    assert!(
        reason.contains(&format!("CoprocessorFault {{ kind: {kind} }}")),
        "{reason}"
    );
    assert!(reason.starts_with("core0"), "{reason}");
    let after = core0(&mut sys).clone();
    assert_eq!(after.reg.pc(), fault_pc, "faulting insn must not retire");
    assert_eq!(
        after.reg.r, before.reg.r,
        "no register writeback on a fault"
    );
    assert_eq!(
        (after.apsr.n, after.apsr.z, after.apsr.c, after.apsr.v),
        (before.apsr.n, before.apsr.z, before.apsr.c, before.apsr.v),
        "no flag writeback on a fault"
    );
    assert_eq!(sys.rcp.cores, rcp_before, "RCP state unchanged on a fault");
}

#[test]
fn panic_halts_with_pc_on_the_panic() {
    expect_fault_after_init(&CDP_PANIC, "Panic");
}

#[test]
fn btrue_fault_leaves_pc_on_the_assertion() {
    let init = crt0_rcp_init();
    let fault_pc = CODE_BASE + 2 * (init.len() as u32 + 2);
    let mut sys = boot_halting(&program(&[&init, &MOV_R2_FALSE, &MCR_BTRUE_R2, &B_DOT]));
    for _ in 0..512 {
        if !sys.step_one() {
            break;
        }
    }
    assert!(sys.halt_reason().unwrap().contains("BoolNotTrue"));
    assert_eq!(core0(&mut sys).reg.pc(), fault_pc);
}

#[test]
fn second_salt_write_halts() {
    expect_fault_after_init(&MCRR_SALT0_R0_R0, "SaltAlreadyValid");
}

#[test]
fn count_check_mismatch_halts() {
    expect_fault_after_init(&MCR_COUNT_CHECK_0X42, "CountMismatch");
}

#[test]
fn uninitialised_salt_faults_everything_but_status_and_salt() {
    // CPACR.CP7 on, no salt: canary_get faults, PC stays.
    let prog = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP7_FULL,
        &STR_R1_R0,
        &MRC_CANARY_GET_0X42_R4,
        &B_DOT,
    ]);
    let mut sys = boot_halting(&prog);
    for _ in 0..512 {
        if !sys.step_one() {
            break;
        }
    }
    assert!(
        sys.halt_reason().unwrap().contains("SaltUninitialized"),
        "{:?}",
        sys.halt_reason()
    );
    assert_eq!(core0(&mut sys).reg.pc(), CODE_BASE + 14);
}

/// Launch core 1 at `CORE1_BASE` running `core1_prog` (which enables its
/// own CPACR.CP7 — each core has its own SCS).
fn launch_core1(sys: &mut Rp2350System, core1_prog: &[u16]) {
    load(sys, CORE1_BASE, core1_prog);
    sys.launch_core1(CORE1_BASE | 1, STACK_TOP - 0x1000, CODE_BASE);
}

#[test]
fn core1_sees_the_salt_core0_wrote() {
    let salt0 = 0x0011_2233_4455_6677u64;
    let salt1 = 0x8899_aabb_ccdd_eeffu64;
    // Core 0: salt itself from r1:r2 (Rt = low word, Rt2 = high word).
    // CPACR.CP7 is enabled by hand so r1 keeps the operand.
    let mut sys = boot(&program(&[&MCRR_SALT0_R1_R2, &B_DOT]));
    sys.scs0.write(0xD88, 0xC000);
    let s = core0(&mut sys);
    s.reg.r[1] = salt0 as u32;
    s.reg.r[2] = (salt0 >> 32) as u32;
    run_to(&mut sys, CODE_BASE + 4);
    assert_eq!(sys.rcp.cores[0].salt, salt0);
    assert!(!sys.rcp.cores[1].salt_valid);

    // Core 0 again, now writing core 1's salt.
    load(
        &mut sys,
        CODE_BASE + 4,
        &program(&[&MCRR_SALT1_R1_R2, &B_DOT]),
    );
    let s = core0(&mut sys);
    s.reg.r[1] = salt1 as u32;
    s.reg.r[2] = (salt1 >> 32) as u32;
    run_to(&mut sys, CODE_BASE + 8);
    assert_eq!(sys.rcp.cores[1].salt, salt1);

    // Core 1: enable CP7, read status and canary(0x42) with its own salt.
    let c1 = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP7_FULL,
        &STR_R1_R0,
        &MRC_P7_STATUS_R3,
        &MRC_CANARY_GET_0X42_R4,
        &B_DOT,
    ]);
    launch_core1(&mut sys, &c1);
    for _ in 0..512 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    let s1 = core1(&mut sys);
    assert_eq!(s1.reg.r[3], RCP_TRUE);
    assert_eq!(s1.reg.r[4], canary_prose(salt1, 0x42));
    assert_ne!(canary_prose(salt0, 0x42), canary_prose(salt1, 0x42));
}

#[test]
fn salt_write_from_core1_halts() {
    // Core 0 parks with nothing salted; core 1 tries to write its salt.
    let mut sys = boot_halting(&B_DOT);
    let c1 = program(&[
        &R0_EQ_CPACR,
        &MOV_R1_CP7_FULL,
        &STR_R1_R0,
        &MCRR_SALT1_R1_R2,
        &B_DOT,
    ]);
    launch_core1(&mut sys, &c1);
    for _ in 0..512 {
        if !sys.step_one() {
            break;
        }
    }
    let reason = sys.halt_reason().unwrap_or("");
    assert!(reason.starts_with("core1"), "{reason}");
    assert!(reason.contains("SaltWriteFromCore1"), "{reason}");
    assert_eq!(core1(&mut sys).reg.pc(), CORE1_BASE + 14);
    assert!(!sys.rcp.cores[1].salt_valid);
}

// ----- fault step F3: RCP fault -> NMI on both cores --------------------

const VTOR0: u32 = 0x2000_2000;
const VTOR1: u32 = 0x2000_3000;
const NMI0: u32 = 0x2000_2100;
const NMI1: u32 = 0x2000_3100;
const BX_LR: [u16; 1] = [0x4770]; // bx lr

/// Core 0 runs crt0 then `tail` under `FaultPolicy::Deliver` with its NMI
/// vector at `NMI0` (running `nmi0`); core 1 parks in `b .` with its NMI
/// vector at `NMI1` (`b .`). Returns the system and the fault PC.
fn boot_nmi(tail: &[u16], nmi0: &[u16]) -> (Rp2350System, u32) {
    let init = crt0_rcp_init();
    let fault_pc = CODE_BASE + 2 * init.len() as u32;
    let mut sys = boot(&program(&[&init, tail, &B_DOT]));
    assert_eq!(sys.fault_policy(), FaultPolicy::Deliver, "default");
    sys.bus
        .sram_mut()
        .load(VTOR0 + 8, &(NMI0 | 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(VTOR1 + 8, &(NMI1 | 1).to_le_bytes());
    load(&mut sys, NMI0, nmi0);
    load(&mut sys, NMI1, &B_DOT);
    sys.scs0.write(0xD08, VTOR0);
    load(&mut sys, CORE1_BASE, &B_DOT);
    sys.launch_core1(CORE1_BASE | 1, STACK_TOP - 0x1000, VTOR1);
    run_to(&mut sys, fault_pc);
    wait_for_fault_check(&mut sys, fault_pc);
    (sys, fault_pc)
}

#[test]
fn rcp_fault_pends_nmi_on_both_cores_and_the_level_re_enters_after_return() {
    let (mut sys, fault_pc) = boot_nmi(&MCR_COUNT_CHECK_0X42, &BX_LR);
    let before = core0(&mut sys).clone();
    let rcp_cores = sys.rcp.cores;
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    // Both cores entered NMI in the same tick.
    assert_eq!(sys.scs0.vectactive(), 2);
    assert_eq!(sys.scs1.vectactive(), 2);
    assert_eq!(core0(&mut sys).reg.pc(), NMI0);
    assert_eq!(core1(&mut sys).reg.pc(), NMI1);
    assert!(!sys.scs0.nmi_pending() && !sys.scs1.nmi_pending());
    // The faulting instruction did not retire; it is the stacked PC.
    let sp = core0(&mut sys).reg.sp_main();
    assert_eq!(sys.bus.sram().read32(sp + 24), Some(fault_pc));
    assert_eq!(sys.bus.sram().read32(sp), Some(before.reg.r[0]));
    assert_eq!(sys.rcp.cores, rcp_cores, "RCP state unchanged");
    assert_eq!(
        sys.rcp.fault,
        Some(mimop_rp2350::cpu::rcp::RcpFaultKind::CountMismatch)
    );
    // No fault status: NMI is not a fault exception.
    assert_eq!((sys.scs0.cfsr(), sys.scs0.hfsr()), (0, 0));
    // The RCP NMI output stays asserted until warm reset (datasheet
    // §3.6.3): the NMI return to the faulting instruction is followed by
    // a fresh NMI entry in the same tick, again with the faulting
    // instruction as the stacked PC — it never gets to retry it.
    for _ in 0..5 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
        assert_eq!(sys.scs0.vectactive(), 2, "NMI re-entered");
        assert_eq!(sys.scs0.active_stack(), &[2], "not nested");
        assert_eq!(core0(&mut sys).reg.pc(), NMI0);
        let sp = core0(&mut sys).reg.sp_main();
        assert_eq!(sys.bus.sram().read32(sp + 24), Some(fault_pc));
    }
    assert_eq!(sys.scs1.vectactive(), 2, "core 1 stays in its NMI (b .)");
    assert!(sys.lockup().is_none());
}

/// ICSR.PENDNMICLR from the NMI handler cannot get rid of the RCP NMI:
/// the level re-pends it after every return.
#[test]
fn rcp_nmi_pendnmiclr_does_not_clear_the_level() {
    // ldr r0, =ICSR ; ldr r1, =PENDNMICLR ; str r1, [r0] ; bx lr
    let handler: [u16; 8] = [
        0x4801, 0x4902, 0x6001, 0x4770, 0xED04, 0xE000, 0x0000, 0x4000,
    ];
    let (mut sys, fault_pc) = boot_nmi(&MCR_COUNT_CHECK_0X42, &handler);
    let mut entries = 0;
    for _ in 0..40 {
        let pc_before = core0(&mut sys).reg.pc();
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
        if core0(&mut sys).reg.pc() == NMI0 && pc_before != NMI0 {
            entries += 1;
        }
    }
    assert!(entries >= 5, "entries = {entries}");
    assert_eq!(sys.scs0.vectactive(), 2);
    let sp = core0(&mut sys).reg.sp_main();
    assert_eq!(sys.bus.sram().read32(sp + 24), Some(fault_pc));
}

/// An RCP fault while core 1 is still parked pends its NMI; the NMI is
/// latched until reset, so launching core 1 afterwards takes it.
#[test]
fn rcp_fault_nmi_survives_a_later_core1_launch() {
    let init = crt0_rcp_init();
    let fault_pc = CODE_BASE + 2 * init.len() as u32;
    let mut sys = boot(&program(&[&init, &MCR_COUNT_CHECK_0X42, &B_DOT]));
    sys.bus
        .sram_mut()
        .load(VTOR0 + 8, &(NMI0 | 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(VTOR1 + 8, &(NMI1 | 1).to_le_bytes());
    load(&mut sys, NMI0, &B_DOT);
    load(&mut sys, NMI1, &B_DOT);
    sys.scs0.write(0xD08, VTOR0);
    run_to(&mut sys, fault_pc);
    wait_for_fault_check(&mut sys, fault_pc);
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(sys.scs0.vectactive(), 2);
    assert!(!sys.core1_is_running());
    assert!(sys.scs1.nmi_pending(), "pended on the parked core");
    // PENDNMICLR on the parked core clears only the pending bit; the RCP
    // NMI line is still asserted.
    sys.scs1.write(0xD04, 1 << 30);
    assert!(!sys.scs1.nmi_pending());
    load(&mut sys, CORE1_BASE, &B_DOT);
    sys.launch_core1(CORE1_BASE | 1, STACK_TOP - 0x1000, VTOR1);
    assert!(sys.scs1.nmi_pending(), "launch is not a warm reset");
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(sys.scs1.vectactive(), 2);
    assert_eq!(core1(&mut sys).reg.pc(), NMI1);
}

#[test]
fn bootrom_style_rcp_panic_nmi_handler_stalls() {
    let (mut sys, _) = boot_nmi(&CDP_PANIC, &CDP_PANIC);
    load(&mut sys, NMI1, &CDP_PANIC);
    sys.scs1.write(0xD88, 0xC000);
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(sys.scs0.vectactive(), 2);
    assert_eq!(
        sys.rcp.fault,
        Some(mimop_rp2350::cpu::rcp::RcpFaultKind::Panic)
    );
    assert!(!sys.step_one());
    let reason = sys.halt_reason().unwrap();
    assert!(reason.starts_with("core1 RCP port stalled"), "{reason}");
    assert!(reason.contains("in exception 2"), "{reason}");
    assert_eq!(core0(&mut sys).reg.pc(), NMI0);
}

/// §3.6.3: the stalled core retires nothing more. The other one runs on.
#[test]
fn stalled_port_holds_only_its_own_core() {
    let (mut sys, _) = boot_nmi(&CDP_PANIC, &CDP_PANIC);
    // adds r0, #1 ; b .-2
    load(&mut sys, NMI1, &[0x3001, 0xE7FD]);
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    let count = core1(&mut sys).reg.r[0];
    let mut batched = sys.fork().unwrap();
    for _ in 0..100 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    batched.run_until(sys.current_tick());
    for sys in [&mut sys, &mut batched] {
        assert_eq!(core0(sys).reg.pc(), NMI0);
        assert!(core1(sys).reg.r[0] >= count + 30);
    }
    assert_eq!(core1(&mut sys).reg, core1(&mut batched).reg);
}

/// §3.6.3: the processors leave the stall when the watchdog resets them.
#[test]
fn watchdog_resets_stalled_cores() {
    use mimop_rp_common::write_kind::WriteKind::{Normal, Set};
    let (mut sys, _) = boot_nmi(&CDP_PANIC, &CDP_PANIC);
    load(&mut sys, NMI1, &CDP_PANIC);
    sys.scs1.write(0xD88, 0xC000);
    let now = sys.current_tick();
    for (address, value, kind) in [
        (0x400d_8004, 10, Normal),
        (0x4010_8034, 12, Normal),
        (0x4010_8030, 1, Set),
        (0x400d_8000, 1 << 30, Set),
        (0x4001_8008, 0x01ff_ffff, Normal),
        // The boot vector of the watchdog scratch registers, datasheet §5.2.4.
        (0x400d_801c, 0xb007_c0d3, Normal),
        (0x400d_8020, (CORE1_BASE | 1) ^ 0x4ff8_3f2d, Normal),
        (0x400d_8024, STACK_TOP, Normal),
        (0x400d_8028, CORE1_BASE | 1, Normal),
    ] {
        assert!(mimop_rp2350::sysctrl::write(
            &mut sys.periph,
            address,
            value,
            kind,
            now.0
        ));
    }
    for _ in 0..20 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    assert!(sys.rcp.fault.is_some());
    sys.run_until(now + mimop::time::TickDelta(3_000));
    assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    assert_eq!(sys.rcp.fault, None);
    assert_eq!(core0(&mut sys).reg.pc(), CORE1_BASE);
}

#[test]
fn rcp_nmi_ignores_primask_and_faultmask() {
    let (mut sys, _) = boot_nmi(&MCR_COUNT_CHECK_0X42, &BX_LR);
    core0(&mut sys).primask = true;
    core0(&mut sys).faultmask = true;
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(sys.scs0.vectactive(), 2, "NMI taken despite FAULTMASK");
    // NMI return keeps FAULTMASK (cleared on every other return); the
    // still-asserted RCP NMI is taken again right after the return.
    assert!(sys.step_one(), "{:?}", sys.halt_reason());
    assert_eq!(sys.scs0.vectactive(), 2, "level NMI re-entered");
    assert!(
        core0(&mut sys).faultmask,
        "FAULTMASK survives the NMI return"
    );
}

// ----- firmware ------------------------------------------------------

#[test]
fn rcp_firmware_runs_clean() {
    let Some(elf) = mimop_testkit::firmware::build_pico_sdk_rp2350_firmware(
        env!("CARGO_MANIFEST_DIR"),
        "rcp_ops",
    ) else {
        return;
    };
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    for _ in 0..4096 {
        if core0(&mut sys).reg.r[0] == DONE {
            break;
        }
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    let salt0 = 0x0123_4567_89ab_cdefu64;
    let salt1 = 0xfedc_ba98_7654_3210u64;
    let s = core0(&mut sys).clone();
    assert_eq!(s.reg.r[0], DONE, "firmware did not finish");
    assert_eq!(s.reg.r[3], RCP_TRUE);
    assert_eq!(s.reg.r[4], canary_prose(salt0, 0x42));
    assert_eq!(s.reg.r[5], canary_prose(salt0, 0xff));

    // 16 delayed instructions completed after the core 0 salt write, then
    // rcp_random_byte returns the output and steps once more.
    let seed = (salt0 >> 40) as u32;
    let before_random = (0..16).fold(seed, |st, _| prng_step(st));
    assert_eq!(s.reg.r[12], prng_output(before_random) as u32);
    let c0 = sys.rcp.cores[0];
    assert_eq!(c0.prng, prng_step(before_random));
    assert_eq!(c0.count, 0x13);
    assert!(c0.salt_valid);
    assert_eq!(c0.salt, salt0);
    let c1 = sys.rcp.cores[1];
    assert_eq!((c1.salt, c1.salt_valid), (salt1, true));
    assert_eq!(c1.prng, (salt1 >> 40) as u32);
}

#[test]
fn delayed_status_replays_across_snapshot() {
    // RP2350 §3.6.3.6, Table 119. Bit 14 alone gives 0x49.
    use mimop::time::Tick;
    let mut s = boot(&program(&[&MRC_P7_STATUS_R3, &B_DOT]));
    s.scs0.write(0xd88, 0xc000);
    s.rcp.cores[0].salt_valid = true;
    s.rcp.cores[0].prng = 1 << 14;
    s.rcp.cores[0].salt = 1 << 54;
    s.run_until(Tick(10));
    assert_eq!(core0(&mut s).reg.pc(), CODE_BASE);
    let mut b = s.fork().unwrap();
    let mut rng = 739u32;
    while s.current_tick().0 < 73 {
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick((s.current_tick().0 + 1 + (rng % 12) as u64).min(73));
        while s.current_tick() < end {
            assert!(s.step_one());
        }
        b.run_until(end);
        assert_eq!(core0(&mut s).reg.pc(), CODE_BASE);
        assert_eq!(core0(&mut b).reg.pc(), CODE_BASE);
    }
    assert!(s.step_one());
    b.run_until(Tick(74));
    assert_eq!(core0(&mut b).reg.r[3], RCP_TRUE);
    assert_eq!(s.rcp, b.rcp);
}
