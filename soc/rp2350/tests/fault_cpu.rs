//! Fault step F1 — CPU-level guarantees behind precise synchronous faults.
//!
//! A faulting instruction must not retire: the system layer stacks the
//! faulting PC and the handler may re-execute or skip it, so no register,
//! writeback, LR or memory update may leak out of an instruction that
//! returns a fault. These tests drive `execute_one` on a `MockBus` (no
//! exception delivery) and pin, per instruction that can raise an F1 fault:
//!
//! * INVSTATE for every interworking branch with target bit 0 = 0 — the
//!   16-bit BX / BLX / POP {PC} included (compatibility change: they used
//!   to clear bit 0 silently) — with no partial commit;
//! * INVSTATE for any instruction executed with EPSR.T = 0;
//! * SVC retires before the SVCall is taken (PC = next instruction,
//!   ITSTATE advanced);
//! * the xPSR T bit follows EPSR.T through stacking and unstacking.
//!
//! Encodings from `arm-none-eabi-as -mcpu=cortex-m33 -mthumb`.

use essiun_core::bus::MockBus;
use essiun_rp2350::cpu::execute::{CpuError, execute_one};
use essiun_rp2350::cpu::state::{CpuState, ExecMode, Registers};

const BASE: u32 = 0x2000_0000;
const DATA: u32 = 0x2000_1000;
const SP: u32 = 0x2004_0000;

fn setup(halfwords: &[u16]) -> (CpuState, MockBus) {
    let mut bus = MockBus::new(BASE, 0x4_2000);
    for (i, hw) in halfwords.iter().enumerate() {
        bus.load(BASE + 2 * i as u32, &hw.to_le_bytes());
    }
    let state = CpuState {
        reg: {
            let mut reg = Registers::default();
            reg.set_sp_main(SP);
            reg.set_lr(0x1111_1111);
            reg.set_pc(BASE);
            reg
        },
        ..Default::default()
    };
    (state, bus)
}

fn words(bus: &mut MockBus, addr: u32, values: &[u32]) {
    for (i, v) in values.iter().enumerate() {
        bus.load(addr + 4 * i as u32, &v.to_le_bytes());
    }
}

/// Run one instruction expecting INVSTATE and assert nothing changed.
fn expect_invstate_no_retire(state: &mut CpuState, bus: &mut MockBus, target: u32) {
    let before = state.reg.clone();
    let err = execute_one(state, bus, &()).unwrap_err();
    assert_eq!(err, CpuError::InvalidState { target });
    let after = &state.reg;
    assert_eq!(after.r, before.r, "core registers changed");
    assert_eq!(after.sp_main(), before.sp_main(), "SP changed");
    assert_eq!(after.lr(), before.lr(), "LR changed");
    assert_eq!(
        after.pc(),
        before.pc(),
        "PC moved off the faulting instruction"
    );
}

#[test]
fn bx16_even_target_is_invstate() {
    let (mut s, mut bus) = setup(&[0x4700]); // bx r0
    s.r[0] = 0x2000_0100;
    expect_invstate_no_retire(&mut s, &mut bus, 0x2000_0100);
}

#[test]
fn bx16_odd_target_and_exc_return_still_branch() {
    let (mut s, mut bus) = setup(&[0x4700]); // bx r0
    s.r[0] = 0x2000_0101;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.pc(), 0x2000_0100);
    let (mut s, mut bus) = setup(&[0x4700]);
    s.set_mode(ExecMode::Handler);
    s.r[0] = 0xFFFF_FFF9;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(
        s.pc(),
        0xFFFF_FFF9,
        "Handler mode: EXC_RETURN kept verbatim"
    );
    // Thread mode: an EXC_RETURN-shaped value is an ordinary branch.
    let (mut s, mut bus) = setup(&[0x4700]);
    s.r[0] = 0xFFFF_FFF9;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.pc(), 0xFFFF_FFF8, "Thread mode: plain branch");
    let (mut s, mut bus) = setup(&[0x4700]);
    s.r[0] = 0xFFFF_FFF8;
    assert_eq!(
        execute_one(&mut s, &mut bus, &()).unwrap_err(),
        CpuError::InvalidState {
            target: 0xFFFF_FFF8
        },
        "Thread mode: even EXC_RETURN-shaped target is INVSTATE"
    );
}

#[test]
fn blx16_even_target_does_not_write_lr() {
    let (mut s, mut bus) = setup(&[0x4780]); // blx r0
    s.r[0] = 0x2000_0200;
    expect_invstate_no_retire(&mut s, &mut bus, 0x2000_0200);
    assert_eq!(s.lr(), 0x1111_1111);
}

#[test]
fn pop16_pc_even_target_commits_nothing() {
    let (mut s, mut bus) = setup(&[0xBD10]); // pop {r4, pc}
    s.set_sp_main(DATA);
    s.r[4] = 0x4444_4444;
    words(&mut bus, DATA, &[0xAAAA_AAAA, 0x2000_0300]);
    expect_invstate_no_retire(&mut s, &mut bus, 0x2000_0300);
    assert_eq!(s.r[4], 0x4444_4444);
    assert_eq!(s.sp_main(), DATA);
}

#[test]
fn pop16_pc_odd_and_exc_return_targets() {
    let (mut s, mut bus) = setup(&[0xBD10]); // pop {r4, pc}
    s.set_sp_main(DATA);
    words(&mut bus, DATA, &[0xAAAA_AAAA, 0x2000_0301]);
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(
        (s.r[4], s.pc(), s.sp_main()),
        (0xAAAA_AAAA, 0x2000_0300, DATA + 8)
    );
    let (mut s, mut bus) = setup(&[0xBD10]);
    s.set_mode(ExecMode::Handler);
    s.set_sp_main(DATA);
    words(&mut bus, DATA, &[1, 0xFFFF_FFF9]);
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.pc(), 0xFFFF_FFF9, "EXC_RETURN popped verbatim");
}

#[test]
fn pop_w_pc_even_target_commits_nothing() {
    let (mut s, mut bus) = setup(&[0xE8BD, 0x8030]); // pop.w {r4, r5, pc}
    s.set_sp_main(DATA);
    words(&mut bus, DATA, &[0xA4, 0xA5, 0x2000_0400]);
    expect_invstate_no_retire(&mut s, &mut bus, 0x2000_0400);
}

#[test]
fn ldm_w_writeback_pc_even_target_commits_nothing() {
    let (mut s, mut bus) = setup(&[0xE8B0, 0x8030]); // ldmia.w r0!, {r4, r5, pc}
    s.r[0] = DATA;
    words(&mut bus, DATA, &[0xA4, 0xA5, 0x2000_0400]);
    expect_invstate_no_retire(&mut s, &mut bus, 0x2000_0400);
    assert_eq!(s.r[0], DATA, "base writeback suppressed");
}

#[test]
fn ldr_w_pc_writeback_even_target_commits_nothing() {
    for insn in [[0xF850, 0xFF04], [0xF850, 0xFB08]] {
        // ldr.w pc, [r0, #4]!  /  ldr.w pc, [r0], #8
        let (mut s, mut bus) = setup(&insn);
        s.r[0] = DATA;
        words(&mut bus, DATA, &[0x2000_0500, 0x2000_0500]);
        expect_invstate_no_retire(&mut s, &mut bus, 0x2000_0500);
        assert_eq!(s.r[0], DATA, "{insn:04X?}: base writeback suppressed");
    }
}

#[test]
fn epsr_t_clear_faults_before_fetch() {
    // Nothing mapped at the PC: the INVSTATE check precedes the fetch.
    let (mut s, mut bus) = setup(&[]);
    s.set_pc(0x0000_0000);
    s.epsr_t = false;
    expect_invstate_no_retire(&mut s, &mut bus, 0);
}

#[test]
fn svc_retires_before_the_exception() {
    let (mut s, mut bus) = setup(&[0xDF05]); // svc #5
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert_eq!(err, CpuError::SvcCall { imm8: 5 });
    assert_eq!(
        s.pc(),
        BASE + 2,
        "stacked return address = next instruction"
    );
}

#[test]
fn svc_in_it_block_advances_itstate() {
    // it eq ; svceq #1 ; nop
    let (mut s, mut bus) = setup(&[0xBF08, 0xDF01, 0xBF00]);
    s.apsr.z = true;
    execute_one(&mut s, &mut bus, &()).unwrap(); // IT
    assert_ne!(s.it_state, 0);
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert_eq!(err, CpuError::SvcCall { imm8: 1 });
    assert_eq!(s.pc(), BASE + 4);
    assert_eq!(s.it_state, 0, "single-instruction IT block finished");
}

#[test]
fn undefined_and_nocp_do_not_retire() {
    // udf #0, udf.w #1
    for insn in [&[0xDE00u16][..], &[0xF7F0, 0xA001][..]] {
        let (mut s, mut bus) = setup(insn);
        let before = s.reg.clone();
        let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
        assert!(
            matches!(err, CpuError::UndefinedInstruction { .. }),
            "{err:?}"
        );
        assert_eq!(s.pc(), before.pc());
    }
    // vpush {s0-s1} with CPACR = 0 (bare MockBus reads CPACR as 0).
    let (mut s, mut bus) = setup(&[0xED2D, 0x0A02]);
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert_eq!(err, CpuError::NoCoprocessor);
    assert_eq!((s.pc(), s.sp_main()), (BASE, SP));
    assert_eq!(s.control() & 0x04, 0, "FPCA not set by a faulting VFP op");
}

#[test]
fn xpsr_t_bit_follows_epsr_t() {
    let (mut s, _) = setup(&[]);
    assert_ne!(s.xpsr() & (1 << 24), 0);
    s.epsr_t = false;
    assert_eq!(s.xpsr() & (1 << 24), 0);
    s.restore_xpsr(1 << 24);
    assert!(s.epsr_t);
    s.restore_xpsr(0);
    assert!(
        !s.epsr_t,
        "an unstacked T = 0 is kept (next insn: INVSTATE)"
    );
}

/// A bare bus (no access policy) still gets the default memory map's
/// execute-never check from the executor: IACCVIOL as
/// `FetchError(AccessViolation)`, before any bus access.
#[test]
fn bare_bus_fetch_from_default_xn_region_is_an_access_violation() {
    for pc in [0x4000_0000u32, 0xE000_0000] {
        let mut state = CpuState {
            reg: {
                let mut reg = Registers::default();
                reg.set_pc(pc);
                reg
            },
            ..Default::default()
        };
        let mut bus = MockBus::new(pc, 0x100);
        assert_eq!(
            execute_one(&mut state, &mut bus, &()),
            Err(CpuError::FetchError(
                essiun_core::bus::BusError::AccessViolation { address: pc }
            ))
        );
        assert!(bus.access_log().is_empty(), "{pc:#x}: no bus access");
    }
}
