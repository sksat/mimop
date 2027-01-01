//! Fault step F3 — NMI, PendSV, SysTick, MemManage IACCVIOL and
//! AIRCR.PRIGROUP on the full `Rp2350System`, driven by assembly firmware
//! built at test time (skipped when the arm-none-eabi toolchain is
//! missing):
//!
//! * `fault_f3.s`: SysTick periodic count (entry spacing = RVR + 1 ticks),
//!   NMI via ICSR.PENDNMISET preempting a PRIMASK + FAULTMASK context
//!   (FAULTMASK survives the NMI return), PRIGROUP 0 vs 5 deciding whether
//!   a pended higher-priority IRQ nests, IACCVIOL through MemManage and its
//!   HardFault escalation.
//! * `wfi_f3.s`: a WFI loop woken by a TIMER0 alarm IRQ on the same tick
//!   as a busy loop, WFI with PRIMASK = 1 waking and taking the IRQ right
//!   after CPSIE, and ICSR VECTACTIVE / RETTOBASE / VECTPENDING /
//!   ISRPENDING read from nested handlers under BASEPRI / PRIMASK.
//! * `ctxsw_f3.s`: a two-task preemptive kernel — SVC starts the first
//!   task on PSP, SysTick pends PendSV, a task yields with SVC, and PendSV
//!   switches r4-r11 / PSP.
//!
//! The RCP-fault → NMI-on-both-cores path is covered with hand-assembled
//! streams in `rcp_e2e.rs`.

use mimop_rp2350::scs::{cfsr, hfsr, shcsr};
use mimop_rp2350::system::{CpuCore, Rp2350System};
use object::{Object, ObjectSymbol};
use std::collections::HashMap;

const REC: u32 = 0x2003_E000;
const LOG0: u32 = 0x2003_E100;
const LOG1: u32 = 0x2003_E120;

fn arm(sys: &Rp2350System) -> &mimop_rp2350::cpu::CpuState {
    let CpuCore::Arm(state) = &sys.core0 else {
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

#[test]
fn asm_firmware_f3_scenarios() {
    let Some(elf) = mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "fault_f3")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let sym = symbols(&elf);
    let at = |name: &str| *sym.get(name).unwrap_or_else(|| panic!("symbol {name}"));

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let done = at("all_done");
    let mut systick_entries = Vec::new();
    let mut enable_tick = None;
    let mut steps = 0;
    let mut wfi_sleep_ticks = 0;
    while arm(&sys).reg.pc() != done {
        if sys.is_wfi_sleeping(0) {
            wfi_sleep_ticks += 1;
            assert_eq!(arm(&sys).reg.pc(), at("s1_wait") + 2, "asleep after WFI");
        }
        if arm(&sys).reg.pc() == at("s1_enable") {
            enable_tick = Some(sys.current_tick().0);
        }
        let before = sys.scs0.vectactive();
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        if before != 15 && sys.scs0.vectactive() == 15 {
            systick_entries.push(sys.current_tick().0);
        }
        steps += 1;
        assert!(steps < 20_000, "firmware did not finish");
    }
    assert_eq!(mem(&sys, REC + 0x60), 0x600D_600D, "all scenarios ran");

    // --- S1: SysTick every RVR + 1 = 1000 ticks, exactly five entries.
    let t0 = enable_tick.expect("SysTick enabled");
    assert_eq!(mem(&sys, REC), 5);
    assert_eq!(
        systick_entries,
        (1..=5).map(|k| t0 + 1000 * k).collect::<Vec<_>>(),
        "entry k at the enabling store's tick + 1000 k"
    );
    // S1's `wfi` loop sleeps between SysTick entries: of the ~5000 ticks
    // only a handful per entry (handler + loop) execute instructions.
    assert!(
        (4800..5000).contains(&wfi_sleep_ticks),
        "WFI sleep ticks = {wfi_sleep_ticks}"
    );
    assert_eq!(mem(&sys, REC + 0x04), 15, "IPSR = SysTick");
    assert_ne!(mem(&sys, REC + 0x08) & shcsr::SYSTICKACT, 0);
    assert!(!sys.scs0.pendst_set());
    assert_eq!(sys.scs0.systick.next_fire(), u64::MAX, "stopped");

    // --- S2: NMI with PRIMASK and FAULTMASK set.
    assert_eq!(mem(&sys, REC + 0x10), 2, "IPSR = NMI");
    assert_eq!(mem(&sys, REC + 0x14), 1, "PRIMASK still set in NMI");
    assert_eq!(mem(&sys, REC + 0x18), 1, "FAULTMASK still set in NMI");
    assert_eq!(mem(&sys, REC + 0x1C), at("s2_after"), "stacked PC");
    assert_eq!(mem(&sys, REC + 0x20), 1, "FAULTMASK survives NMI return");
    let icsr = mem(&sys, REC + 0x24);
    assert_eq!(icsr & 0x1FF, 2, "VECTACTIVE");
    assert_eq!(icsr & (1 << 31), 0, "PENDNMISET cleared by entry");

    // --- S3: PRIGROUP 0 nests IRQ1 inside IRQ0; PRIGROUP 5 does not.
    let log = |base: u32| (0..3).map(|i| mem(&sys, base + 4 * i)).collect::<Vec<_>>();
    assert_eq!(log(LOG0), vec![0x10, 0x11, 0x1F], "PRIGROUP 0: nested");
    assert_eq!(
        log(LOG1),
        vec![0x10, 0x1F, 0x11],
        "PRIGROUP 5: after return"
    );
    assert_eq!(sys.scs0.aircr_prigroup(), 0, "restored");

    // --- S4: IACCVIOL.
    assert_eq!(mem(&sys, REC + 0x40), cfsr::IACCVIOL, "no MMARVALID");
    assert_eq!(mem(&sys, REC + 0x44), 0x4000_0000, "stacked PC = XN target");
    assert_eq!(mem(&sys, REC + 0x48), 4, "IPSR = MemManage");
    assert_eq!(mem(&sys, REC + 0x4C), 0, "MMFAR not written");
    assert_eq!(mem(&sys, REC + 0x50), cfsr::IACCVIOL);
    assert_eq!(mem(&sys, REC + 0x54), hfsr::FORCED);
    assert_eq!(mem(&sys, REC + 0x58), 0xE000_0000);
    assert_eq!(sys.scs0.cfsr(), 0, "handlers W1C'd CFSR");
    assert_eq!(sys.scs0.vectactive(), 0);
}

#[test]
fn asm_firmware_wfi_timer_wake_and_icsr() {
    let Some(elf) = mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "wfi_f3")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    const TICKS_PER_US: u64 = 150;
    let sym = symbols(&elf);
    let at = |name: &str| *sym.get(name).unwrap_or_else(|| panic!("symbol {name}"));
    let irq0 = at("irq0_handler");
    let done = at("all_done");

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let mut irq0_entries = Vec::new();
    let mut wakes = Vec::new();
    let mut sleep_ticks = 0u64;
    let mut steps = 0;
    while arm(&sys).reg.pc() != done {
        let was_sleeping = sys.is_wfi_sleeping(0);
        if was_sleeping {
            sleep_ticks += 1;
        }
        let before = arm(&sys).reg.pc();
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        if was_sleeping && !sys.is_wfi_sleeping(0) {
            wakes.push(sys.current_tick().0);
        }
        if before != irq0 && arm(&sys).reg.pc() == irq0 {
            irq0_entries.push(sys.current_tick().0);
        }
        steps += 1;
        assert!(steps < 50_000, "firmware did not finish");
    }
    assert_eq!(mem(&sys, REC + 0x60), 0x600D_600D, "all scenarios ran");
    assert_eq!(mem(&sys, REC + 0x04), 3);
    let alarm_tick = |off: u32| mem(&sys, REC + off) as u64 * TICKS_PER_US;

    // --- W1 / W2: the alarm IRQ is taken on the tick TIMELR reaches the
    // alarm, whether the core sleeps in WFI or busy-waits.
    assert_eq!(irq0_entries[0], alarm_tick(0x00), "W1 (WFI) entry tick");
    assert_eq!(irq0_entries[1], alarm_tick(0x08), "W2 (busy) entry tick");
    assert_eq!(wakes[0], alarm_tick(0x00), "W1 woke on the alarm tick");
    assert_eq!(mem(&sys, REC + 0x20), at("w1_wait") + 2, "W1 stacked PC");
    // W1 and W3 each sleep ~20 us = 3000 ticks.
    assert!(
        (5800..6000).contains(&sleep_ticks),
        "WFI sleep ticks = {sleep_ticks}"
    );

    // --- W3: PRIMASK = 1. The alarm wakes the WFI on its tick, the two
    // NOPs and CPSIE run, and the IRQ is taken right after CPSIE.
    assert_eq!(wakes.len(), 2);
    assert_eq!(wakes[1], alarm_tick(0x0C), "W3 woke on the alarm tick");
    assert_eq!(
        irq0_entries[2],
        wakes[1] + 8,
        "Table 371 restart, nop, nop, cpsie i, IRQ"
    );
    assert_eq!(mem(&sys, REC + 0x28), at("w3_after"), "stacked PC");

    // --- W4: ICSR from nested handlers.
    const RETTOBASE: u32 = 1 << 11;
    const ISRPENDING: u32 = 1 << 22;
    let icsr = |off: u32| mem(&sys, REC + off) & !(0x1FF << 12 | 0x1FF);
    let vecta = |off: u32| mem(&sys, REC + off) & 0x1FF;
    let vectp = |off: u32| (mem(&sys, REC + off) >> 12) & 0x1FF;
    // IRQ1 alone: VECTACTIVE 17, RETTOBASE, nothing pending.
    assert_eq!(vecta(0x30), 17);
    assert_eq!(icsr(0x30), RETTOBASE);
    assert_eq!(vectp(0x30), 0);
    // IRQ2 nested in IRQ1 with IRQ3 (0xC0) pended: not RETTOBASE, and
    // VECTPENDING shows IRQ3 although it cannot preempt.
    assert_eq!(vecta(0x34), 18);
    assert_eq!(icsr(0x34), ISRPENDING);
    assert_eq!(vectp(0x34), 19);
    // Back in IRQ1: BASEPRI = 0x80 hides IRQ3 from VECTPENDING ...
    assert_eq!(vecta(0x38), 17);
    assert_eq!(icsr(0x38), RETTOBASE | ISRPENDING);
    assert_eq!(vectp(0x38), 0, "BASEPRI masks IRQ3");
    // ... BASEPRI = 0 shows it, and PRIMASK does not hide it.
    assert_eq!(vectp(0x3C), 19);
    assert_eq!(vectp(0x40), 19, "PRIMASK has no effect on VECTPENDING");
    assert_eq!(mem(&sys, REC + 0x44), 1, "IRQ3 ran after IRQ1 returned");
    assert_eq!(sys.scs0.vectactive(), 0);
}

#[test]
fn asm_firmware_two_task_context_switch() {
    let Some(elf) = mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "ctxsw_f3")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    const TCB: u32 = 0x2003_E000;
    const CNT_A: u32 = 0x2003_E020;
    const CNT_B: u32 = 0x2003_E024;
    const CORRUPT: u32 = 0x2003_E028;
    let sym = symbols(&elf);
    let pendsv = sym["pendsv_handler"];

    let systick = sym["systick_handler"];
    let svc = sym["svc_handler"];

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let mut switch_ticks = Vec::new();
    // TCB[0] (outgoing task) at each PendSV entry.
    let mut outgoing = Vec::new();
    let mut systick_ticks = Vec::new();
    // Scheduled SysTick 1 -> 0 ticks (distinct `next_fire` values).
    let mut fires: Vec<u64> = Vec::new();
    for _ in 0..20_000 {
        let nf = sys.scs0.systick.next_fire();
        if nf != u64::MAX && fires.last() != Some(&nf) {
            fires.push(nf);
        }
        let before = arm(&sys).reg.pc();
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        let pc = arm(&sys).reg.pc();
        let stack = sys.scs0.active_stack().to_vec();
        // PendSV is only ever the outermost active exception: it never
        // preempts SysTick (0x80) or SVCall (0x00), though SysTick may
        // preempt it.
        assert!(
            stack.iter().skip(1).all(|&e| e != 14),
            "PendSV nested inside {stack:?}"
        );
        assert!(stack.len() <= 2, "{stack:?}");
        if before != pendsv && pc == pendsv {
            // Lowest priority: PendSV runs only once SysTick / SVCall
            // returned (tail-chained or from Thread), never nested.
            assert_eq!(stack, vec![14], "PendSV entered nested");
            switch_ticks.push(sys.current_tick().0);
            outgoing.push(mem(&sys, TCB));
        }
        if before != systick && pc == systick {
            assert!(
                stack == vec![15] || stack == vec![14, 15],
                "SysTick preempts Thread or PendSV only: {stack:?}"
            );
            systick_ticks.push(sys.current_tick().0);
        }
        if before != svc && pc == svc {
            assert_eq!(stack, vec![11], "SVC from Thread mode only");
        }
    }
    // Switches strictly alternate A -> B -> A ...
    assert_eq!(
        outgoing,
        (0..outgoing.len() as u32)
            .map(|i| i % 2)
            .collect::<Vec<_>>(),
        "switch sequence"
    );
    // SysTick fires on the RVR + 1 = 500-tick grid of the enable, and
    // each fire is taken a few ticks later at most (exception entry, or
    // waiting for a higher-priority SVCall to return).
    assert!(systick_ticks.len() >= 2, "{systick_ticks:?}");
    assert!(
        fires.windows(2).all(|w| w[1] - w[0] == 500),
        "SysTick fire ticks {fires:?}"
    );
    for (k, &t) in systick_ticks.iter().enumerate() {
        let fire = fires[k];
        assert!(
            (fire..fire + 20).contains(&t),
            "SysTick entry {k} at {t}, fire at {fire}"
        );
    }
    assert_eq!(systick_ticks.len() as u32, mem(&sys, TCB + 20));
    assert_eq!(mem(&sys, CORRUPT), 0, "a task saw a corrupted r6");
    let switches = mem(&sys, TCB + 12);
    let yields = mem(&sys, TCB + 16);
    let systicks = mem(&sys, TCB + 20);
    assert!(switches >= 8, "switches = {switches}");
    assert_eq!(switches as usize, switch_ticks.len());
    assert!(yields >= 1, "task B yielded via SVC");
    assert!(systicks >= 1, "SysTick drove at least one switch");
    // PENDSVSET is a single pending bit: a SysTick that pends PendSV while
    // a yield's pend is still outstanding coalesces into one switch.
    assert!(
        switches <= yields + systicks,
        "switches {switches} > yields {yields} + SysTicks {systicks}"
    );
    assert!(
        mem(&sys, CNT_A) > 0 && mem(&sys, CNT_B) > 0,
        "both tasks ran"
    );
    // Thread mode on the process stack, inside one of the task stacks.
    let s = arm(&sys);
    assert_eq!(s.control() & 0x2, 0x2, "CONTROL.SPSEL = PSP");
    assert!(
        (0x2002_F000..0x2003_1000).contains(&s.reg.sp_process()),
        "PSP = {:#x}",
        s.reg.sp_process()
    );
    assert_eq!(sys.scs0.vectactive(), 0);
    assert!(!sys.scs0.pendsv_set());
    assert!(sys.scs0.active_stack().is_empty());
}
