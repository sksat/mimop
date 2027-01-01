//! RP2350 Global Exclusive Monitor (datasheet §2.1.6) and SIO hardware
//! spinlocks (§3.1.4, RP2350-E2) on the full `Rp2350System`, driven by
//! hand-assembled Thumb code on both cores in lockstep (`step_one` runs
//! core 0 then core 1 each tick), so every interleaving below is exact.
//!
//! The monitor and spinlock rules themselves are unit-tested in
//! `src/exclusive.rs` / `src/sio.rs`; these tests pin the wiring: which
//! writes the fabric snoops, what an out-of-SRAM exclusive does, and how
//! the SIO spinlock window decodes for CPU loads and stores.

use mimop::rtt_poller::RttMemory;
use mimop_rp2350::exclusive::Reservation;
use mimop_rp2350::system::{CpuCore, Rp2350System};

const CODE0: u32 = 0x2000_0000;
const CODE1: u32 = 0x2000_0100;
/// Reserved word; its granule is `X..X + 16`.
const X: u32 = 0x2000_2000;
const SIO: u32 = 0xD000_0000;
const SPINLOCK0: u32 = SIO + 0x100;

const LDREX_R1_R0: [u16; 2] = [0xE850, 0x1F00];
const STREX_R2_R1_R0: [u16; 2] = [0xE840, 0x1200];
const CLREX: [u16; 2] = [0xF3BF, 0x8F2F];
const NOP: u16 = 0xBF00;
const B_DOT: u16 = 0xE7FE;
const STR_R3_R4: u16 = 0x6023;
const LDR_R1_R0: u16 = 0x6801;
const STR_R3_R0: u16 = 0x6003;

fn cat(parts: &[&[u16]]) -> Vec<u16> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

fn load(sys: &mut Rp2350System, addr: u32, hws: &[u16]) {
    let bytes: Vec<u8> = hws.iter().flat_map(|h| h.to_le_bytes()).collect();
    sys.bus.sram_mut().load(addr, &bytes);
}

fn arm(sys: &mut Rp2350System, core: u32) -> &mut mimop_rp2350::cpu::CpuState {
    let slot = if core == 0 {
        &mut sys.core0
    } else {
        &mut sys.core1
    };
    let CpuCore::Arm(s) = slot else {
        unreachable!()
    };
    s
}

/// Core 0 runs `c0` from CODE0; core 1 (when `c1` is given) runs it from
/// CODE1 starting on the same tick. `regs` seeds r0..r7 on both cores.
fn two_cores(c0: &[u16], c1: Option<&[u16]>, regs: [u32; 8]) -> Rp2350System {
    let mut sys = Rp2350System::new();
    load(&mut sys, CODE0, c0);
    if let Some(c1) = c1 {
        load(&mut sys, CODE1, c1);
        sys.launch_core1(CODE1 | 1, 0x2007_0000, CODE0);
    }
    for core in 0..2 {
        let s = arm(&mut sys, core);
        s.reg.r[..8].copy_from_slice(&regs);
        s.reg.set_sp_main(0x2007_8000 - core * 0x1000);
    }
    arm(&mut sys, 0).reg.set_pc(CODE0);
    sys
}

fn run(sys: &mut Rp2350System, ticks: usize) {
    for _ in 0..ticks {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
}

fn mem(sys: &mut Rp2350System, addr: u32) -> u32 {
    sys.bus.sram_mut().read32(addr).unwrap()
}

/// core0: LDREX ; NOP ; NOP ; STREX ; B .   core1: NOP ; <store> ; B .
/// The core1 store lands strictly between core0's LDREX and STREX.
fn race_plain_store(core1_store: u16, r4: u32) -> Rp2350System {
    let c0 = cat(&[&LDREX_R1_R0, &[NOP, NOP], &STREX_R2_R1_R0, &[B_DOT]]);
    let c1 = [NOP, core1_store, B_DOT];
    // r0 = X, r3 = value core1 stores, r4 = core1 store address.
    let mut sys = two_cores(&c0, Some(&c1), [X, 0, 0xFF, 0xAA, r4, 0, 0, 0]);
    sys.bus.sram_mut().load(X, &0x11u32.to_le_bytes());
    run(&mut sys, 6);
    sys
}

#[test]
fn other_core_plain_store_to_the_reserved_word_fails_the_strex() {
    let mut sys = race_plain_store(STR_R3_R4, X);
    assert_eq!(arm(&mut sys, 0).reg.r[2], 1, "STREX must fail");
    assert_eq!(mem(&mut sys, X), 0xAA, "core1's store is not overwritten");
}

#[test]
fn other_core_plain_store_elsewhere_in_the_granule_fails_the_strex() {
    let mut sys = race_plain_store(STR_R3_R4, X + 8);
    assert_eq!(arm(&mut sys, 0).reg.r[2], 1);
    assert_eq!(mem(&mut sys, X), 0x11, "shot-down STREX writes nothing");
    assert_eq!(mem(&mut sys, X + 8), 0xAA);
    // A byte store to the granule's last byte (STRB R3, [R4, #15]).
    let mut sys = race_plain_store(0x73E3, X);
    assert_eq!(arm(&mut sys, 0).reg.r[2], 1);
}

#[test]
fn other_core_store_to_the_next_granule_does_not_disturb_the_strex() {
    let mut sys = race_plain_store(STR_R3_R4, X + 16);
    assert_eq!(arm(&mut sys, 0).reg.r[2], 0, "STREX succeeds");
    assert_eq!(mem(&mut sys, X), 0x11);
    assert_eq!(mem(&mut sys, X + 16), 0xAA);
}

#[test]
fn own_plain_store_to_the_granule_keeps_the_reservation() {
    // LDREX r1,[r0] ; STR r3,[r4] ; STREX r2,r1,[r0]
    let c0 = cat(&[&LDREX_R1_R0, &[STR_R3_R4], &STREX_R2_R1_R0, &[B_DOT]]);
    let mut sys = two_cores(&c0, None, [X, 0, 0xFF, 0xAA, X + 4, 0, 0, 0]);
    run(&mut sys, 3);
    assert_eq!(arm(&mut sys, 0).reg.r[2], 0);
}

#[test]
fn clrex_clears_the_local_monitor_but_not_the_global_reservation() {
    let c0 = cat(&[&LDREX_R1_R0, &CLREX, &STREX_R2_R1_R0, &[B_DOT]]);
    let mut sys = two_cores(&c0, None, [X + 4, 0, 0xFF, 0, 0, 0, 0, 0]);
    run(&mut sys, 2);
    assert_eq!(arm(&mut sys, 0).local_monitor, None);
    assert_eq!(
        sys.global_monitor.reservation(0),
        Some(Reservation {
            granule: X,
            size: 4
        })
    );
    run(&mut sys, 1);
    assert_eq!(arm(&mut sys, 0).reg.r[2], 1, "local monitor fails it");
    assert_eq!(
        sys.global_monitor.reservation(0),
        Some(Reservation {
            granule: X,
            size: 4
        }),
        "a locally failing STREX never reaches the bus"
    );
}

#[test]
fn strex_after_ldrex_on_the_other_core_is_not_a_reservation() {
    // Only the PE that made the reservation can use it.
    let c0 = cat(&[&LDREX_R1_R0, &[B_DOT]]);
    let c1 = cat(&[&[NOP], &LDREX_R1_R0, &STREX_R2_R1_R0, &[B_DOT]]);
    let mut sys = two_cores(&c0, Some(&c1), [X, 0, 0xFF, 0, 0, 0, 0, 0]);
    run(&mut sys, 4);
    assert_eq!(arm(&mut sys, 1).reg.r[2], 0, "core1's own pair succeeds");
    assert_eq!(
        sys.global_monitor.reservation(0),
        None,
        "core1's successful exclusive write cleared core0's reservation"
    );
}

/// §2.1.6.2: outside main SRAM every exclusive reports failure and the
/// exclusive write is *not* suppressed.
#[test]
fn exclusives_outside_main_sram_fail_but_still_write() {
    // LDREX r6,[r7] (SRAM) ; LDREX r5,[r0] (SIO GPIO_OUT) ; STREX r2,r1,[r0]
    let c0 = cat(&[
        &[0xE857, 0x6F00],
        &[0xE850, 0x5F00],
        &STREX_R2_R1_R0,
        &[B_DOT],
    ]);
    let mut sys = two_cores(&c0, None, [SIO + 0x010, 0x55, 0xFF, 0, 0, 0, 0, X]);
    run(&mut sys, 1);
    assert!(sys.global_monitor.reservation(0).is_some());
    run(&mut sys, 1);
    assert_eq!(
        sys.global_monitor.reservation(0),
        None,
        "exclusive read off SRAM opens the reservation"
    );
    run(&mut sys, 1);
    assert_eq!(arm(&mut sys, 0).reg.r[2], 1, "STREX reports failure");
    assert_eq!(
        sys.periph.sio.gpio.out(),
        0x55,
        "but the write went through"
    );
}

/// Exception stacking by the other core is a write like any other: core1
/// takes an SVC whose 8-word frame lands on core0's reserved granule.
#[test]
fn other_core_exception_stacking_onto_the_granule_fails_the_strex() {
    const SVC_HANDLER: u32 = CODE1 + 0x40;
    // core1 SP just above the frame: frame = sp-32 .. sp.
    for (core1_sp, expect_rd) in [(X + 32, 1u32), (X + 48, 0)] {
        let c0 = cat(&[&LDREX_R1_R0, &[NOP; 6], &STREX_R2_R1_R0, &[B_DOT]]);
        let c1 = [NOP, 0xDF00 /* SVC #0 */, B_DOT];
        let mut sys = two_cores(&c0, Some(&c1), [X, 0, 0xFF, 0, 0, 0, 0, 0]);
        // core1's VTOR is CODE0 (see `two_cores`): SVCall is vector 11.
        sys.bus
            .sram_mut()
            .load(CODE0 + 11 * 4, &(SVC_HANDLER | 1).to_le_bytes());
        load(&mut sys, SVC_HANDLER, &[B_DOT]);
        arm(&mut sys, 1).reg.set_sp_main(core1_sp);
        run(&mut sys, 10);
        assert_eq!(
            arm(&mut sys, 1).reg.pc(),
            SVC_HANDLER,
            "core1 is in the SVC handler"
        );
        assert_eq!(
            arm(&mut sys, 0).reg.r[2],
            expect_rd,
            "core1 SP {core1_sp:#x}"
        );
    }
}

#[test]
fn debugger_write_to_the_granule_clears_the_reservation() {
    let c0 = cat(&[&LDREX_R1_R0, &STREX_R2_R1_R0, &[B_DOT]]);
    let mut sys = two_cores(&c0, None, [X, 0, 0xFF, 0, 0, 0, 0, 0]);
    run(&mut sys, 1);
    assert_eq!(sys.write_memory(X + 12, &[0x5A]), 1);
    assert_eq!(sys.global_monitor.reservation(0), None);
    run(&mut sys, 1);
    assert_eq!(arm(&mut sys, 0).reg.r[2], 1);
}

// --- SIO hardware spinlocks through the CPU bus ---------------------------

#[test]
fn simultaneous_spinlock_claim_is_won_by_core0() {
    // Both: LDR r1,[r0] (claim SPINLOCK31) on the same tick.
    // core0 then releases (STR r3,[r0]); core1 retries one tick later.
    let c0 = [LDR_R1_R0, STR_R3_R0, B_DOT];
    let c1 = [LDR_R1_R0, NOP, LDR_R1_R0, B_DOT];
    let lock31 = SPINLOCK0 + 4 * 31;
    let mut sys = two_cores(&c0, Some(&c1), [lock31, 0xFF, 0, 0, 0, 0, 0, 0]);
    run(&mut sys, 1);
    assert_eq!(arm(&mut sys, 0).reg.r[1], 1 << 31, "core0 wins the tie");
    assert_eq!(arm(&mut sys, 1).reg.r[1], 0, "core1 sees it locked");
    assert_eq!(sys.periph.sio.spinlock_state(), 1 << 31);
    run(&mut sys, 1);
    assert_eq!(sys.periph.sio.spinlock_state(), 0, "core0 released it");
    run(&mut sys, 1);
    assert_eq!(arm(&mut sys, 1).reg.r[1], 1 << 31, "core1 claims it now");
    assert_eq!(sys.periph.sio.spinlock_state(), 1 << 31);
}

#[test]
fn sub_word_store_to_a_spinlock_releases_it() {
    // LDR r1,[r0] (claim) ; STRB r3,[r0,#1]  and  LDR ; STRH r3,[r0,#2]
    for store in [0x7043u16, 0x8043] {
        let c0 = [LDR_R1_R0, store, B_DOT];
        let lock5 = SPINLOCK0 + 4 * 5;
        let mut sys = two_cores(&c0, None, [lock5, 0, 0, 0, 0, 0, 0, 0]);
        run(&mut sys, 1);
        assert_eq!(sys.periph.sio.spinlock_state(), 1 << 5);
        run(&mut sys, 1);
        assert_eq!(sys.periph.sio.spinlock_state(), 0, "store {store:#06x}");
    }
}

#[test]
fn e2_store_to_high_sio_register_releases_an_aliased_spinlock() {
    // LDR r1,[r0] (claim SPINLOCK0) ; STR r3,[r5] (DOORBELL_OUT_SET)
    let c0 = [LDR_R1_R0, 0x602B, B_DOT];
    let mut sys = two_cores(&c0, None, [SPINLOCK0, 0, 0, 0, 0, SIO + 0x180, 0, 0]);
    run(&mut sys, 1);
    assert_eq!(sys.periph.sio.spinlock_state(), 1);
    run(&mut sys, 1);
    assert_eq!(
        sys.periph.sio.spinlock_state(),
        0,
        "RP2350-E2 spurious release"
    );
}

// --- Dual-core firmware: pico-sdk spin locks + atomics --------------------

fn symbols(elf: &[u8]) -> std::collections::HashMap<String, u32> {
    use object::{Object, ObjectSymbol};
    let file = object::File::parse(elf).expect("parse ELF");
    file.symbols()
        .filter_map(|s| Some((s.name().ok()?.to_string(), s.address() as u32)))
        .collect()
}

/// `tests/firmware/spinlock_mc.s`: both cores run 200 iterations of each
/// phase (see the firmware header). Mutual exclusion must hold exactly for
/// the pico-sdk software lock (ldaexb/strexb + stlb release, the RP2350
/// default), the SIO hardware lock (PICO_USE_SW_SPIN_LOCKS=0) and a
/// ldrex/strex fetch-add, while the unlocked control loses updates.
#[test]
fn pico_sdk_spin_locks_are_mutually_exclusive_across_cores() {
    const ITERS: u32 = 200;
    let Some(elf) =
        mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "spinlock_mc")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let sym = symbols(&elf);
    let addr = |name: &str| *sym.get(name).unwrap_or_else(|| panic!("symbol {name}"));
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let done = addr("spin_done") & !1;
    let mut steps = 0u32;
    while arm(&mut sys, 0).reg.pc() != done {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        steps += 1;
        if steps >= 2_000_000 {
            let (pc0, pc1) = (arm(&mut sys, 0).reg.pc(), arm(&mut sys, 1).reg.pc());
            panic!(
                "firmware did not finish: pc0={pc0:#x} pc1={pc1:#x} core1 running={}",
                sys.core1_is_running()
            );
        }
    }
    assert!(sys.core1_is_running());
    let pair = |sys: &mut Rp2350System, name: &str| {
        let a = addr(name);
        [mem(sys, a), mem(sys, a + 4)]
    };

    assert_eq!(mem(&mut sys, addr("sw_counter")), 2 * ITERS, "SW spin lock");
    assert_eq!(mem(&mut sys, addr("hw_counter")), 2 * ITERS, "HW spin lock");
    assert_eq!(mem(&mut sys, addr("atomic_counter")), 2 * ITERS, "atomics");
    assert_eq!(
        sys.bus.sram_mut().read8(addr("sw_lock")).unwrap(),
        0,
        "SW lock released"
    );
    assert_eq!(sys.periph.sio.spinlock_state(), 0, "HW lock released");

    // The phases really raced: the locks were seen held by the other core,
    // STREXes failed, and without a lock updates are lost.
    let contended_sw = pair(&mut sys, "contended_sw");
    let strexb_fail_sw = pair(&mut sys, "strexb_fail_sw");
    let contended_hw = pair(&mut sys, "contended_hw");
    let strex_fail = pair(&mut sys, "strex_fail");
    eprintln!(
        "contended_sw={contended_sw:?} strexb_fail_sw={strexb_fail_sw:?} contended_hw={contended_hw:?} \
         strex_fail={strex_fail:?} steps={steps} plain={}",
        mem(&mut sys, addr("plain_counter"))
    );
    // Lockstep execution is deterministic, so the race outcome is pinned
    // exactly: a change in step ordering or snoop timing shows up here.
    // Phase 0's per-core delay makes both SW-lock retry paths fire on both
    // cores (lock seen taken, and a strexb shot down by the other core's
    // successful claim); phase 2's does the same for the fetch-add STREX.
    // (Launch timing is part of this: core0 waits for the boot ROM's ENTRY
    // echo, as pico-sdk does, before it enters run_all.)
    assert_eq!(contended_sw, [135, 168], "SW lock seen taken");
    assert_eq!(strexb_fail_sw, [43, 31], "SW lock strexb shot down");
    assert_eq!(contended_hw, [199, 199], "HW lock seen taken");
    assert_eq!(strex_fail, [22, 37], "fetch-add STREX failures");
    // The unlocked control loses exactly half the updates in lockstep.
    assert_eq!(mem(&mut sys, addr("plain_counter")), ITERS, "control");
}

/// `spinlock_mc.s` writes the SDK lock/unlock sequences out so it can count
/// each retry cause; this keeps that reproduction tied to the pinned SDK
/// header, so an SDK bump that changes the sequence fails here.
#[test]
fn instrumented_spin_lock_sequence_matches_sdk() {
    let Some(path) = mimop_testkit::firmware::pico_sdk_source(
        "src/rp2_common/hardware_sync_spin_lock/include/hardware/sync/spin_lock.h",
    ) else {
        return;
    };
    let sdk = std::fs::read_to_string(path).expect("read pinned SDK spin lock header");
    let ours = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/firmware/spinlock_mc.s"
    ))
    .expect("read instrumented spin lock firmware");
    let normalize = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
    let lock = sdk
        .split_once("#define SW_SPIN_LOCK_LOCK(lock)")
        .expect("SDK software lock macro")
        .1
        .split_once("#elif")
        .expect("SDK ARM software lock branch")
        .0;
    let mut instructions: Vec<String> = lock
        .lines()
        .filter_map(|line| {
            if !line.trim_start().starts_with('"') {
                return None;
            }
            let (_, tail) = line.split_once('"')?;
            let (instruction, _) = tail.split_once('"')?;
            let instruction = instruction.trim_end_matches("\\n");
            (instruction != "1:").then(|| normalize(instruction))
        })
        .collect();
    assert_eq!(instructions.len(), 7);
    for instruction in &mut instructions {
        *instruction = instruction
            .replace("%0", "r0")
            .replace("%1", "r1")
            .replace("%2", "r5");
    }
    instructions[3] = instructions[3].replace("1b", "p0_retry");
    instructions[6] = instructions[6].replace("1b", "p0_strex_failed");
    let phase0 = ours
        .split_once("1:  ldaexb")
        .expect("phase 0 claim loop")
        .1
        .split_once("@ critical section")
        .expect("phase 0 critical section")
        .0;
    let actual: Vec<String> = std::iter::once("ldaexb  r1, [r5]")
        .chain(phase0.lines().skip(1))
        .map(|line| normalize(line.split('@').next().unwrap().trim()))
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(actual, [instructions, vec!["dmb".into()]].concat());

    let unlock = sdk
        .split_once("#define SW_SPIN_LOCK_UNLOCK(lock)")
        .expect("SDK software unlock macro")
        .1
        .split_once("#elif")
        .expect("SDK ARM software unlock branch")
        .0;
    assert!(unlock.contains("\"stlb %0, [%1]\\n\""));
    assert!(ours.contains("movs    r0, #0\n    stlb    r0, [r5]"));

    let blocking = sdk
        .split_once("static void spin_lock_unsafe_blocking")
        .expect("SDK unsafe blocking lock")
        .1
        .split_once("static bool spin_try_lock_unsafe")
        .expect("SDK unsafe blocking lock end")
        .0;
    assert!(blocking.contains("while (__builtin_expect(!*lock, 0))"));
    assert!(blocking.contains("__mem_fence_acquire();"));
    assert!(ours.contains("1:  ldr     r0, [r5]\n    cmp     r0, #0\n    beq     1b\n    dmb"));
    let release = sdk
        .split_once("static void spin_unlock_unsafe")
        .expect("SDK unsafe unlock")
        .1
        .split_once("static uint32_t spin_lock_blocking")
        .expect("SDK unsafe unlock end")
        .0;
    assert!(release.contains("__mem_fence_release();"));
    assert!(release.contains("*lock = 0;"));
    assert!(ours.contains("dmb\n    movs    r0, #0\n    str     r0, [r5]"));
}

const WFE: u16 = 0xbf20;

#[test]
fn peer_stores_signal_in_slot_order() {
    let waiter = cat(&[&LDREX_R1_R0, &[WFE, 0x3501, B_DOT]]);
    for writer in 0..2 {
        for store in [
            vec![NOP, NOP, STR_R3_R0],
            vec![NOP, NOP, 0xc40a], // STM r4!, {r1,r3} crosses into X
            cat(&[&LDREX_R1_R0, &[NOP], &STREX_R2_R1_R0]),
            vec![NOP, NOP, 0xdf00],
        ] {
            let (a, b) = if writer == 0 {
                (&store, &waiter)
            } else {
                (&waiter, &store)
            };
            let mut s = two_cores(a, Some(b), [X, 0, 99, 1, X - 4, 0, 0, 0]);
            // Table 371 LIGHT_SLEEP isolates slot ordering from restart latency.
            s.scs0.eppb_write(8, 1);
            s.scs1.eppb_write(8, 1);
            arm(&mut s, writer).reg.set_sp_main(X + 32);
            s.scs0.write(0xd08, CODE0);
            s.bus
                .sram_mut()
                .load(CODE0 + 44, &(CODE0 + 81).to_le_bytes());
            run(&mut s, 2);
            let peer = 1 - writer;
            assert!(s.is_wfe_sleeping(peer as usize));
            run(&mut s, 1);
            assert!(s.event_register(peer as usize), "{writer} {store:x?}");
            assert!(!s.is_wfe_sleeping(peer as usize));
            assert_eq!(arm(&mut s, peer).reg.r[5], 1 - writer);
            if store.ends_with(&STREX_R2_R1_R0) {
                assert_eq!(arm(&mut s, writer).reg.r[2], 0);
            }
            run(&mut s, 1);
            assert_eq!(arm(&mut s, peer).reg.r[5], 1);
        }
    }
}

#[test]
fn global_event_survives_clrex_and_is_consumed_once() {
    let code = cat(&[&LDREX_R1_R0, &CLREX, &[NOP, WFE, WFE]]);
    let mut s = two_cores(
        &code,
        Some(&[NOP, NOP, STR_R3_R0, B_DOT]),
        [X, 0, 0, 0, 0, 0, 0, 0],
    );
    run(&mut s, 3);
    assert!(s.event_register(0));
    run(&mut s, 1);
    assert!(!s.is_wfe_sleeping(0) && !s.event_register(0));
    run(&mut s, 1);
    assert!(s.is_wfe_sleeping(0));
}

#[test]
fn own_strex_signals_only_the_writer_once() {
    let code = cat(&[&LDREX_R1_R0, &STREX_R2_R1_R0, &[WFE, WFE]]);
    for writer in 0..2 {
        for shot_down in [false, true] {
            let idle = &[B_DOT][..];
            let (a, b) = if writer == 0 {
                (&code[..], idle)
            } else {
                (idle, &code[..])
            };
            let mut s = two_cores(a, Some(b), [X, 0, 99, 0, 0, 0, 0, 0]);
            run(&mut s, 1);
            if shot_down {
                // Keep the exact local tag so STREX reaches the bus.
                s.global_monitor.exclusive_read(writer, X + 16, 4);
            }
            run(&mut s, 1);
            assert_eq!(arm(&mut s, writer).reg.r[2], u32::from(shot_down));
            assert_eq!(s.global_monitor.reservation(writer), None);
            let core = writer as usize;
            assert!(s.event_register(core) && !s.event_register(1 - core));
            run(&mut s, 1);
            assert!(!s.is_wfe_sleeping(core) && !s.event_register(core));
            run(&mut s, 1);
            assert!(s.is_wfe_sleeping(core));
        }
    }
}

#[test]
fn off_sram_ldrex_signals_once() {
    let code = cat(&[&LDREX_R1_R0, &[0xe854, 0x1f00, WFE, WFE]]);
    let mut s = two_cores(&code, None, [X, 0, 0, 0, SIO + 0x10, 0, 0, 0]);
    run(&mut s, 3);
    assert!(!s.is_wfe_sleeping(0) && !s.event_register(0));
    run(&mut s, 1);
    assert!(s.is_wfe_sleeping(0));
}

#[test]
fn retained_reservation_leaves_first_wfe_asleep() {
    let strexb = [0xe8c0, 0x3f42];
    for op in [&[STR_R3_R0][..], &[NOP], &[0xe854, 0x1f00], &CLREX, &strexb] {
        let code = cat(&[&LDREX_R1_R0, op, &[WFE, B_DOT]]);
        let mut s = two_cores(
            &code,
            Some(&[NOP, NOP, STR_R3_R4, B_DOT]),
            [X, 0, 99, 0, X + 32, 0, 0, 0],
        );
        arm(&mut s, 0).reg.r[4] = X + 16;
        run(&mut s, 4);
        assert!(s.is_wfe_sleeping(0) && !s.event_register(0), "{op:x?}");
        assert!(s.global_monitor.reservation(0).is_some());
        if op == strexb {
            assert_eq!(arm(&mut s, 0).reg.r[2], 1);
        }
    }
}

#[test]
fn sdk_spin_unlock_with_wait_consumes_own_event_before_peer_sev() {
    // LDAEXB r1,[r0]; STREXB r2,r3,[r0]; STLB r4,[r0]
    let lock = [
        0xe8d0, 0x1fcf, 0xe8c0, 0x3f42, 0xe8c0, 0x4f8f, WFE, 0xb662, WFE, 0x3501,
    ];
    let peer = [NOP, NOP, NOP, NOP, NOP, NOP, 0xbf40, B_DOT];
    let mut s = two_cores(&lock, Some(&peer), [X, 0, 99, 1, 0, 0, 0, 0]);
    arm(&mut s, 0).reg.primask = true;
    run(&mut s, 2);
    assert_eq!(arm(&mut s, 0).reg.r[2], 0);
    assert_eq!(mem(&mut s, X), 1);
    assert!(s.event_register(0));
    run(&mut s, 2);
    assert_eq!(mem(&mut s, X), 0);
    assert!(!s.is_wfe_sleeping(0) && !s.event_register(0));
    assert!(arm(&mut s, 0).reg.primask);
    run(&mut s, 2);
    assert!(!arm(&mut s, 0).reg.primask);
    assert!(s.is_wfe_sleeping(0));
    run(&mut s, 1);
    assert!(!s.is_wfe_sleeping(0) && s.event_register(0));
    run(&mut s, 6);
    assert_eq!(arm(&mut s, 0).reg.r[5], 1);
}

#[test]
fn store_release_unlocks_without_sev() {
    // LDAEX r1,[r0]; CBZ r1,acquire; WFE; B retry; acquire: STLEX r2,r3,[r0]
    let waiter = [0xe8d0, 0x1fef, 0xb109, WFE, 0xe7fa, 0xe8c0, 0x3fe2, B_DOT];
    let holder = [NOP, NOP, NOP, 0xe8c0, 0x4faf, B_DOT];
    let mut s = two_cores(&waiter, Some(&holder), [X, 0, 99, 1, 0, 0, 0, 0]);
    s.bus.sram_mut().load(X, &1u32.to_le_bytes());
    run(&mut s, 3);
    assert!(s.is_wfe_sleeping(0));
    run(&mut s, 10);
    assert_eq!(arm(&mut s, 0).reg.r[2], 0);
    assert_eq!(mem(&mut s, X), 1);
}
