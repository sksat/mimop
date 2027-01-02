//! Secure and Non-secure code together on the RP2350 Cortex-M33 (Armv8-M Security Extension,
//! DDI0553). Both are in the firmware `trustzone.s`, which logs what each check observes.

use mimop::{state::SaveState, time::Tick};
use mimop_rp2350::cpu::CpuState;
use mimop_rp2350::system::{CpuCore, Rp2350System};
use mimop_testkit::firmware::build_m33_asm;
use object::{Object, ObjectSymbol};

/// Next free word of the log.
const LOGP: u32 = 0x2002_0000;
const LOG: u32 = 0x2002_0010;
const NS_STACK: u32 = 0x2003_0000;
const S_DATA: u32 = 0x2004_0000;
const SECRET: u32 = 0x3FC0_0000;

// EXC_RETURN. S: the background is Secure. ES: the exception is Secure.
const ES: u32 = 1;
const S: u32 = 1 << 6;
const DCRS: u32 = 1 << 5;
const NO_FP: u32 = 1 << 4;
/// To Thread mode on the main stack, with a frame that holds the FP registers.
const FRAME: u32 = 0xFFFF_FF88;

// SFSR.
const INVEP: u32 = 1;
const INVIS: u32 = 1 << 1;
const INVER: u32 = 1 << 2;
const AUVIOL_AT: u32 = 1 << 3 | 1 << 6;
const INVTRAN: u32 = 1 << 4;
/// BFSR: PRECISERR and BFARVALID.
const PRECISE_AT: u32 = 0x8200;

// The TT result.
const SRVALID: u32 = 1 << 17;
const SECURE_RW: u32 = 3 << 18;
const NON_SECURE_RW: u32 = 3 << 20;
const SECURE: u32 = 1 << 22;
/// The region of the IDAU that holds SRAM.
const IDAU_SRAM: u32 = 1 << 23 | 4 << 24;

fn cpu(sys: &Rp2350System) -> &CpuState {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!()
    };
    state
}

fn firmware() -> Option<Vec<u8>> {
    let elf = build_m33_asm(env!("CARGO_MANIFEST_DIR"), "trustzone");
    if elf.is_none() {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
    }
    elf
}

fn symbol(elf: &[u8], name: &str) -> u32 {
    let file = object::File::parse(elf).unwrap();
    let symbol = file.symbols().find(|s| s.name() == Ok(name)).unwrap();
    symbol.address() as u32 & !1
}

fn log(sys: &Rp2350System) -> Vec<u32> {
    let word = |address| sys.bus.sram().read32(address).unwrap();
    (LOG..word(LOGP)).step_by(4).map(word).collect()
}

fn start(elf: &[u8]) -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).unwrap();
    sys
}

/// Steps until the firmware is done. Returns the time.
fn finish(sys: &mut Rp2350System, done: u32) -> Tick {
    for _ in 0..20_000 {
        if cpu(sys).reg.pc() == done {
            return sys.current_tick;
        }
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    panic!("the firmware did not finish: {:x?}", log(sys));
}

#[test]
fn firmware_observes_both_states() {
    let Some(elf) = firmware() else { return };
    let mut sys = start(&elf);
    finish(&mut sys, symbol(&elf, "all_done"));
    let log = log(&sys);
    let mut log = log.iter().copied();
    let mut check = |what: &str, expected: &[u32]| {
        let actual: Vec<u32> = log.by_ref().take(expected.len()).collect();
        assert_eq!(actual, expected, "{what}: {actual:#x?}");
    };
    let ns_start = symbol(&elf, "ns_start");

    check("SAU_RLAR", &[0x5FFF_FFE1]);
    // BUSFAULTENA stays clear in the Non-secure view: AIRCR.BFHFNMINS = 0.
    let [vtor, vtor_ns, shcsr_ns] = [0x2000_0000, ns_start, 0x0005_0000];
    check("registers of both banks", &[vtor, vtor_ns, shcsr_ns]);

    check("FNC_RETURN", &[0xFEFF_FFFF]);
    check("VTOR and its alias from Non-secure code", &[vtor_ns, 0]);
    check("SAU and SHCSR from Non-secure code", &[0, shcsr_ns]);
    check("TT from Non-secure code", &[SECURE_RW]);
    let lr = 0; // SG clears bit 0.
    check("veneer: LR, IPSR, MSP_NS", &[lr, 0, NS_STACK - 8]);
    check("the value it returns, CONTROL_NS", &[42, 0]);

    let sau = |region: u32| SRVALID | region << 8 | SECURE_RW;
    check("TTA of Non-secure code", &[sau(0) | NON_SECURE_RW]);
    check("TT of Secure RAM", &[SECURE_RW | SECURE | IDAU_SRAM]);
    check("TT of the veneers", &[sau(1) | SECURE | IDAU_SRAM]);
    check("TTAT of Non-secure RAM", &[sau(2) | NON_SECURE_RW]);

    let from_ns = FRAME | DCRS | NO_FP | ES;
    check("a read", &[AUVIOL_AT, S_DATA, from_ns, S_DATA]);
    check("a write", &[AUVIOL_AT, S_DATA, from_ns]);
    check("a call into ordinary Secure code", &[INVEP, from_ns]);
    check("a call into a veneer after its SG", &[INVEP, from_ns]);
    check("the boot RAM", &[PRECISE_AT, 0x400E_0000, from_ns]);
    check("a write to ACCESSCTRL", &[0xFC]);
    check("a Secure peripheral", &[PRECISE_AT, 0x4007_0018, from_ns]);

    check("BX", &[INVTRAN, from_ns | S, symbol(&elf, "ns_return") | 1]);
    let handler_sp = NS_STACK - 8 - 32 - 8;
    check("Non-secure SVC", &[from_ns & !ES, lr, 11, handler_sp, 11]);
    check("Secure SVC", &[from_ns | S, 0x5C]);

    // ns_irq: EXC_RETURN, then the OR of r4-r11, s0 and s16.
    let ns_irq = FRAME | DCRS;
    let s_irq = ns_irq | ES;
    check("ISER1 and its Non-secure view", &[0xC000, 0x8000]);
    check(
        "Non-secure interrupt of Secure code",
        &[ns_irq | S, 0, SECRET, 0],
    );
    check("Secure registers after it", &[60, SECRET]);
    check("with FPCCR.TS", &[ns_irq | S, 0, 0, 0, SECRET]);

    // What Secure code left in r4-r11 and the FP registers before the call is Non-secure's to
    // see: only exceptions clear them.
    let [_, seen, ..] = log_of_ns_registers(&sys);
    let in_ns = [ns_irq, seen, SECRET, SECRET];
    check("its own interrupt", &in_ns);
    check("STIR of a Secure interrupt", &[0x88, 0x89]);
    check("STIR of its own", &in_ns);
    check("PRIMASK_NS holds off both", &[0x8A]);
    check("both, the Secure one first", &[s_irq, 0x46]);
    check("its own after that", &in_ns);
    let in_s = [ns_irq | S, 0, SECRET, SECRET];
    check("both in Secure code", &[s_irq | S, 0x46]);
    check("the Non-secure one after that", &in_s);
    check("the Non-secure one first", &in_s);
    check(
        "callee registers stay stacked",
        &[(s_irq | S) & !DCRS, 0x46],
    );

    check("BASEPRI_S against Non-secure priority 0", &in_s);
    check("the same with AIRCR.PRIS", &[0x99, 0x98]);
    check("both afterwards", &[s_irq | S, 0x46]);
    check("both afterwards", &in_s);

    for (what, fault) in [("F8", INVIS), ("F9", INVER), ("D8", INVER)] {
        let chained = (from_ns | S) & !DCRS;
        check(what, &[ns_irq, fault, chained, 0x77]);
    }

    check("NSU is the only bit that NSP opens", &[0xFE]);
    let unprivileged = [PRECISE_AT, 0x4006_00A0, from_ns | S];
    check("an unprivileged write to ACCESSCTRL", &unprivileged);
    check("before and after LOCK.CORE0", &[0xFC, 0xFC]);
    check("both stacks are balanced", &[0x2005_0000, NS_STACK]);
    assert_eq!(log.next(), None);
}

/// The entries of the first interrupt in Non-secure code.
fn log_of_ns_registers(sys: &Rp2350System) -> [u32; 4] {
    let log = log(sys);
    let at = log.iter().position(|v| *v == FRAME | DCRS).unwrap();
    log[at..at + 4].try_into().unwrap()
}

#[test]
fn batches_and_restored_states_agree_with_single_steps() {
    let Some(elf) = firmware() else { return };
    let done = symbol(&elf, "all_done");
    let registers = |sys: &Rp2350System| (sys.current_tick, cpu(sys).reg.clone());
    let mut reference = start(&elf);
    let mut steps = vec![registers(&reference)];
    while cpu(&reference).reg.pc() != done {
        reference.step_one();
        steps.push(registers(&reference));
    }
    let end = reference.current_tick;

    // The chunks put the start and the end of a batch at every instruction.
    for chunk in [1, 7, 64, end.0] {
        for first in 1..=chunk.min(7) {
            let mut batch = start(&elf);
            let mut at = first;
            while batch.current_tick < end {
                batch.run_until(Tick(at.min(end.0)));
                let now = batch.current_tick.0 as usize;
                assert_eq!(registers(&batch), steps[now], "chunks of {chunk}");
                at += chunk;
            }
            assert_eq!(log(&batch), log(&reference));
        }
    }

    let mut sys = start(&elf);
    while sys.current_tick < end {
        for _ in 0..29 {
            sys.step_one();
        }
        let mut restored = Rp2350System::new();
        restored.restore_state(&sys.save_state().unwrap()).unwrap();
        sys = restored;
    }
    assert_eq!(log(&sys), log(&reference));
}
