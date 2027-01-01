//! FreeRTOS ARM_CM33_NTZ integration on RP2350 virtual time.
use mimop::time::Tick;
use mimop_rp2350::leniency::Leniency;
use mimop_rp2350::system::Rp2350System;
use mimop_testkit::firmware::build_rp2350_freertos;
use mimop_testkit::firmware_pins::{KnownBuild, check};
use object::{Object, ObjectSymbol};
use std::sync::OnceLock;

const MARKERS: u32 = 0x2007_0000;
const DONE_VALUE: u32 = 0x444f_4e45;
const LIMIT: u64 = 6_000_000;
const KNOWN_BUILDS: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "b60d27cb0e534c22",
        toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
        values: &[
            ("done", 3_956_091),
            ("systick_phase", 193_809),
            ("first_systick_edge", 343_809),
            ("timer0_entry", 421_350),
            ("wfi_first_wake", 1_321_950),
            ("wfi_second_wake", 1_393_809),
            ("fp_iters_0", 1_032),
            ("fp_iters_1", 1_243),
            ("done_rtos_tick", 24),
        ],
    },
    KnownBuild {
        fingerprint: "c871b8b220ff5ff1",
        toolchain: "arm-none-eabi-gcc 13.2.1 (ubuntu-24.04 15:13.2.rel1-2, CI)",
        values: &[
            ("done", 3_956_260),
            ("systick_phase", 193_944),
            ("first_systick_edge", 343_944),
            ("timer0_entry", 421_650),
            ("wfi_first_wake", 1_321_650),
            ("wfi_second_wake", 1_393_944),
            ("fp_iters_0", 1_031),
            ("fp_iters_1", 1_243),
            ("done_rtos_tick", 24),
        ],
    },
    KnownBuild {
        fingerprint: "148ba703db43d68e",
        toolchain: "arm-none-eabi-gcc 14.2.1 (ubuntu-26.04 15:14.2.rel1-1)",
        values: &[
            ("done", 3_956_178),
            ("systick_phase", 193_894),
            ("first_systick_edge", 343_894),
            ("timer0_entry", 421_500),
            ("wfi_first_wake", 1_321_500),
            ("wfi_second_wake", 1_393_894),
            ("fp_iters_0", 1_031),
            ("fp_iters_1", 1_243),
            ("done_rtos_tick", 24),
        ],
    },
];
// Word offsets and lengths must match struct markers in markers.h.
mod marker {
    pub const FAIL: u32 = 0;
    pub const DONE: u32 = 1;
    pub const IDLE: u32 = 2;
    pub const MILESTONES: usize = 8;
    pub const IRQ_COUNT: u32 = 4 + MILESTONES as u32;
    pub const IRQ_MASKED_VIOLATION: u32 = IRQ_COUNT + 1;
    pub const FP_BAD: u32 = IRQ_COUNT + 2;
    pub const FP_ITERS: u32 = FP_BAD + 1;
    pub const HIGH_COUNT: u32 = IRQ_COUNT + 5;
    pub const LOW_COUNT: u32 = HIGH_COUNT + 1;
    pub const HIGH_BASEPRI: u32 = HIGH_COUNT + 2;
    pub const CEILING_COUNT: u32 = HIGH_COUNT + 3;
    pub const STKOF_ARMED: u32 = HIGH_COUNT + 4;
    pub const STKOF1_CFSR: u32 = HIGH_COUNT + 5;
    pub const STKOF1_PSPLIM: u32 = HIGH_COUNT + 6;
    pub const STKOF2_CFSR: u32 = HIGH_COUNT + 7;
    pub const STKOF2_PSP: u32 = HIGH_COUNT + 8;
    pub const STKOF2_PSPLIM: u32 = HIGH_COUNT + 9;
    pub const STKOF_DONE: u32 = HIGH_COUNT + 10;
    pub const SPARE3_COUNT: u32 = HIGH_COUNT + 11;
    pub const STKOF_TCB: u32 = HIGH_COUNT + 12;
    pub const STKOF2_IRQ_AT_FAULT: u32 = HIGH_COUNT + 13;
    pub const LOG_COUNT: u32 = HIGH_COUNT + 14;
    pub const LOG: u32 = LOG_COUNT + 1;
    pub const LOG_LEN: u32 = 8;
    pub const TICK_COUNT: u32 = LOG + LOG_LEN + 1;
    pub const TICK_EDGES: u32 = TICK_COUNT + 1;
    pub const TICK_EDGES_LEN: u32 = 32;
    pub const WORD_COUNT: u32 = TICK_EDGES + TICK_EDGES_LEN;
}
static FIRMWARE: OnceLock<Option<Vec<u8>>> = OnceLock::new();

fn firmware() -> Option<&'static Vec<u8>> {
    FIRMWARE
        .get_or_init(|| {
            let elf = build_rp2350_freertos(env!("CARGO_MANIFEST_DIR"))?;
            let obj = object::File::parse(elf.as_slice()).expect("ELF parse");
            let symbol = obj
                .symbols()
                .find(|s| s.name() == Ok("test_markers"))
                .expect("marker symbol");
            assert_eq!(symbol.address(), u64::from(MARKERS));
            Some(elf)
        })
        .as_ref()
}

fn word(sys: &Rp2350System, offset: u32) -> u32 {
    sys.bus
        .sram()
        .read32(MARKERS + offset * 4)
        .expect("marker address")
}

#[test]
fn freertos_demo() {
    let Some(elf) = firmware() else { return };
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).expect("load FreeRTOS ELF");
    let mut slept = false;
    let mut transcript = Vec::new();
    while sys.time().0 < LIMIT && word(&sys, marker::DONE) != DONE_VALUE {
        let next = (sys.time().0 + 10_000).min(LIMIT);
        sys.run_until_time(Tick(next));
        slept |= sys.is_wfi_sleeping(0);
        transcript.extend(sys.periph.uart0.drain_tx());
        assert!(
            !sys.is_halted(),
            "{}; UART={}",
            sys.debug_summary(),
            String::from_utf8_lossy(&transcript)
        );
        assert_eq!(
            word(&sys, marker::FAIL),
            0,
            "UART={}",
            String::from_utf8_lossy(&transcript)
        );
    }
    assert_eq!(
        word(&sys, marker::DONE),
        DONE_VALUE,
        "timeout at {}; UART={}",
        sys.time().0,
        String::from_utf8_lossy(&transcript)
    );
    let fp_iters = [
        word(&sys, marker::FP_ITERS),
        word(&sys, marker::FP_ITERS + 1),
    ];
    sys.run_until_time(Tick(sys.time().0 + 1_000_000));
    transcript.extend(sys.periph.uart0.drain_tx());
    assert!(!sys.is_halted(), "{}", sys.debug_summary());
    assert_eq!(word(&sys, marker::FAIL), 0);
    slept |= sys.is_wfi_sleeping(0);
    assert!(slept, "idle task never entered WFI");
    // The 200-iteration SUBS/BNE delay costs at least 400 cycles per pass;
    // compiler-dependent work prevents a useful universal lower bound.
    assert!((1..=2_250).contains(&fp_iters[0]));
    assert!((1..=2_250).contains(&fp_iters[1]));
    assert!(sys.batched_ticks() > 0);
    assert_eq!(word(&sys, marker::IRQ_COUNT), 5);
    assert_eq!(word(&sys, marker::IRQ_MASKED_VIOLATION), 0);
    assert_eq!(word(&sys, marker::FP_BAD), 0);
    assert_eq!(
        (
            word(&sys, marker::HIGH_COUNT),
            word(&sys, marker::LOW_COUNT),
            word(&sys, marker::HIGH_BASEPRI)
        ),
        (1, 1, 0x20)
    );
    assert_eq!(word(&sys, marker::CEILING_COUNT), 1);
    assert_eq!(word(&sys, marker::STKOF_ARMED), 3);
    assert_ne!(word(&sys, marker::STKOF1_CFSR) & (1 << 20), 0);
    assert_ne!(word(&sys, marker::STKOF1_PSPLIM), 0);
    let stack_base = sys
        .bus
        .sram()
        .read32(word(&sys, marker::STKOF_TCB) + 48)
        .unwrap();
    assert_eq!(word(&sys, marker::STKOF1_PSPLIM), stack_base);
    assert_ne!(word(&sys, marker::STKOF2_CFSR) & (1 << 20), 0);
    assert_eq!(
        word(&sys, marker::STKOF2_PSP),
        word(&sys, marker::STKOF2_PSPLIM)
    );
    assert_eq!(word(&sys, marker::STKOF2_PSPLIM), stack_base);
    assert_eq!(
        word(&sys, marker::STKOF1_PSPLIM),
        word(&sys, marker::STKOF2_PSPLIM)
    );
    assert_eq!(word(&sys, marker::STKOF_DONE), 1);
    assert_eq!(word(&sys, marker::STKOF2_IRQ_AT_FAULT), 0);
    assert_eq!(word(&sys, marker::SPARE3_COUNT), 1);
    assert_eq!(word(&sys, marker::LOG_COUNT), 5);
    assert_eq!(
        (0..5)
            .map(|i| word(&sys, marker::LOG + i))
            .collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    assert_eq!(
        sys.leniencies(),
        [Leniency::ResetsAccessUngated, Leniency::PllInstantLock]
    );
    let actual = String::from_utf8(transcript).expect("ASCII UART");
    // The idle hook keeps counting after the firmware prints IDLE, so the
    // printed value is only bounded by the final marker.
    let idle: u32 = actual
        .lines()
        .find_map(|line| line.strip_prefix("IDLE "))
        .expect("IDLE UART line")
        .parse()
        .expect("IDLE count");
    assert!((1..=word(&sys, marker::IDLE)).contains(&idle));
    // COUNT is four A-task increments plus three B-task increments.
    let expected = include_str!("firmware-freertos/expected/freertos_demo.txt")
        .replace("{FP_ITERS_0}", &fp_iters[0].to_string())
        .replace("{FP_ITERS_1}", &fp_iters[1].to_string())
        .replace(
            "{DONE_RTOS_TICK}",
            actual
                .lines()
                .find_map(|line| line.strip_prefix("DONE 1 t="))
                .expect("DONE UART line"),
        )
        .replace("{IDLE}", &idle.to_string());
    assert_eq!(actual, expected);
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    regs: [u32; 13],
    pc: u32,
    lr: u32,
    xpsr: u32,
    control: u8,
    primask: bool,
    basepri: u8,
    faultmask: bool,
    msp: u32,
    psp: u32,
    msplim: u32,
    psplim: u32,
    fp: [u32; 32],
    fpscr: u32,
    fpccr: u32,
    fpcar: u32,
    scs: [u32; 5],
    systick: [u32; 3],
    nvic: [u32; 4],
    timer: [u32; 3],
    markers: Vec<u32>,
    heap_hash: u64,
    sleeping: bool,
}

fn snapshot(sys: &Rp2350System, heap: (u32, u32)) -> Snapshot {
    let mimop_rp2350::system::CpuCore::Arm(st) = &sys.core0 else {
        panic!("ARM core")
    };
    let r = &st.reg;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for addr in (heap.0..heap.1).step_by(4) {
        hash ^= u64::from(sys.bus.sram().read32(addr).unwrap());
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    Snapshot {
        regs: r.r[..13].try_into().unwrap(),
        pc: r.pc(),
        lr: r.lr(),
        xpsr: r.xpsr(),
        control: r.control(),
        primask: r.primask,
        basepri: r.basepri,
        faultmask: r.faultmask,
        msp: r.sp_main(),
        psp: r.sp_process(),
        msplim: r.msplim,
        psplim: r.psplim,
        fp: r.s,
        fpscr: r.fpscr,
        fpccr: sys.scs0.fpccr(),
        fpcar: sys.scs0.fpcar(),
        scs: [
            sys.scs0.read(0xd04),
            sys.scs0.shcsr(),
            sys.scs0.shpr1(),
            sys.scs0.shpr2(),
            sys.scs0.shpr3(),
        ],
        systick: [0x10, 0x14, 0x18].map(|offset| sys.scs0.systick.peek(offset)),
        nvic: [
            sys.nvic0.pending_word(0),
            sys.nvic0.pending_word(1),
            sys.nvic0.enabled_word(0),
            sys.nvic0.enabled_word(1),
        ],
        timer: [0x20, 0x10, 0x3c]
            .map(|offset| sys.periph.timer0.debug_read(sys.current_tick, offset)),
        markers: (0..marker::WORD_COUNT).map(|i| word(sys, i)).collect(),
        heap_hash: hash,
        sleeping: sys.is_wfi_sleeping(0),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Replay {
    events: Vec<u8>,
    timed_events: Vec<(u64, u8)>,
    done_tick: Option<u64>,
    milestones: Vec<(u64, Snapshot)>,
    tick_edges: Vec<(u64, u32)>,
    physical_edges: Vec<u64>,
    slept: bool,
    batched: u64,
    lazy_saved: bool,
    lazy_saved_isr: bool,
    psplim_checks: u64,
}

// The DONE UART line must finish; GCC 13 completes it at about 4.5M ticks.
const REPLAY_END: u64 = 4_800_000;
struct Brackets {
    systick: [u64; 3],
    timer0: [u64; 2],
    wfi_first: [u64; 3],
    wfi_second: [u64; 3],
    done: u64,
    milestones: [u64; 12],
}

fn discover(elf: &[u8]) -> Brackets {
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).expect("load FreeRTOS ELF");
    let mut edge = None;
    let mut timer0 = None;
    let mut wakes = Vec::new();
    let mut done = None;
    while sys.time().0 < REPLAY_END && (done.is_none() || wakes.len() < 2) {
        let before = sys.time().0;
        let next_systick = sys.scs0.systick.next_fire();
        let sleeping = sys.is_wfi_sleeping(0);
        let ipsr = match &sys.core0 {
            mimop_rp2350::system::CpuCore::Arm(st) => st.reg.exception_number,
            _ => unreachable!(),
        };
        sys.step_one();
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
        let tick = sys.time().0;
        if sys.current_tick.0 == next_systick && edge.is_none() {
            edge = Some(tick);
        }
        let next_ipsr = match &sys.core0 {
            mimop_rp2350::system::CpuCore::Arm(st) => st.reg.exception_number,
            _ => unreachable!(),
        };
        if ipsr == 0 && next_ipsr == 16 && timer0.is_none() {
            timer0 = Some([before, tick]);
        }
        if sleeping && !sys.is_wfi_sleeping(0) {
            wakes.push((tick, sys.current_tick.0 == next_systick));
        }
        if done.is_none() && word(&sys, marker::DONE) == DONE_VALUE {
            done = Some(tick);
        }
    }
    let systick_edge = edge.expect("SysTick edge");
    let systick = [systick_edge - 1, systick_edge, systick_edge + 1];
    let timer0 = timer0.expect("TIMER0 IRQ entry");
    let first_wake = wakes
        .iter()
        .find(|(_, on_edge)| !on_edge)
        .expect("non-SysTick WFI wake")
        .0;
    let second_wake = wakes
        .iter()
        .find(|&&(tick, on_edge)| on_edge && tick > first_wake)
        .expect("SysTick WFI wake")
        .0;
    let wfi_first = [first_wake - 1, first_wake, first_wake + 1];
    let wfi_second = [second_wake - 1, second_wake, second_wake + 1];
    let done = done.expect("DONE write");
    let milestones = [
        systick[0],
        systick[1],
        systick[2],
        timer0[0],
        timer0[1],
        wfi_first[0],
        wfi_first[1],
        wfi_first[2],
        wfi_second[0],
        wfi_second[1],
        wfi_second[2],
        done,
    ];
    let names = [
        "SysTick -1",
        "SysTick edge",
        "SysTick +1",
        "TIMER0 before",
        "TIMER0 entry",
        "WFI first -1",
        "WFI first wake",
        "WFI first +1",
        "WFI second -1",
        "WFI second wake",
        "WFI second +1",
        "DONE",
    ];
    for (index, pair) in milestones.windows(2).enumerate() {
        assert!(
            pair[0] < pair[1],
            "discovered bracket {} -> {} is not ascending: {pair:?}",
            names[index],
            names[index + 1]
        );
    }
    Brackets {
        systick,
        timer0,
        wfi_first,
        wfi_second,
        done,
        milestones,
    }
}

fn symbol_address(elf: &[u8], name: &str) -> u32 {
    let obj = object::File::parse(elf).unwrap();
    obj.symbols()
        .find(|s| s.name() == Ok(name))
        .expect("ELF symbol")
        .address() as u32
}

fn heap_range(elf: &[u8]) -> (u32, u32) {
    let obj = object::File::parse(elf).unwrap();
    let symbol = obj
        .symbols()
        .find(|s| s.name() == Ok("ucHeap"))
        .expect("ucHeap symbol");
    let start = symbol.address() as u32;
    (start, start + symbol.size() as u32)
}

enum ReplayMode {
    StepOne,
    FineBatch,
    CoarseBatch,
}

fn replay(elf: &[u8], mode: ReplayMode, brackets: &Brackets) -> Replay {
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).expect("load FreeRTOS ELF");
    let heap = heap_range(elf);
    let tcb_symbol = symbol_address(elf, "pxCurrentTCB");
    let mut out = Replay {
        events: Vec::new(),
        timed_events: Vec::new(),
        done_tick: None,
        milestones: Vec::new(),
        tick_edges: Vec::new(),
        physical_edges: Vec::new(),
        slept: false,
        batched: 0,
        lazy_saved: false,
        lazy_saved_isr: false,
        psplim_checks: 0,
    };
    let mut lazy_candidate: Option<(u32, [u32; 16])> = None;

    while sys.time().0 < REPLAY_END {
        let now = sys.time().0;
        let next_systick = sys.scs0.systick.next_fire();
        let milestone = brackets
            .milestones
            .iter()
            .copied()
            .find(|&t| t > now)
            .unwrap_or(REPLAY_END);
        if !matches!(mode, ReplayMode::StepOne) {
            let target = match mode {
                ReplayMode::FineBatch => {
                    let due = sys.periph.uart0.next_tx_due(now).unwrap_or(now + 5_000);
                    (now + 5_000).min(due.max(now + 1)).min(milestone)
                }
                ReplayMode::CoarseBatch => (now + 50_000).min(milestone),
                ReplayMode::StepOne => unreachable!(),
            }
            .min(REPLAY_END);
            sys.run_until_time(Tick(target));
        } else {
            sys.step_one();
        }
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
        let tick = sys.time().0;
        if matches!(mode, ReplayMode::StepOne) && sys.current_tick.0 == next_systick {
            out.physical_edges.push(tick);
        }
        out.slept |= sys.is_wfi_sleeping(0);
        if matches!(mode, ReplayMode::StepOne) {
            let count = word(&sys, marker::TICK_COUNT) as usize;
            if count > out.tick_edges.len() {
                assert_eq!(count, out.tick_edges.len() + 1);
                out.tick_edges
                    .push((tick, word(&sys, marker::TICK_EDGES + count as u32 - 1)));
            }
            let mimop_rp2350::system::CpuCore::Arm(st) = &sys.core0 else {
                unreachable!()
            };
            if st.reg.exception_number == 0 && st.reg.control() & 2 != 0 {
                let tcb = sys.bus.sram().read32(tcb_symbol).expect("TCB pointer");
                // TCB_t: pxTopOfStack (4), two ListItems (20 each), uxPriority (4); no MPU or list integrity words.
                let stack = sys.bus.sram().read32(tcb + 48).expect("pxStack");
                assert_ne!(st.reg.psplim, 0, "PSPLIM must be set on task restore");
                assert_eq!(
                    st.reg.psplim, stack,
                    "PSPLIM must track pxCurrentTCB->pxStack"
                );
                if out.psplim_checks == 0 {
                    let top = sys.bus.sram().read32(tcb).expect("pxTopOfStack");
                    assert!((heap.0..heap.1).contains(&stack) && stack < top);
                }
                out.psplim_checks += 1;
            }
            let fpcar = sys.scs0.fpcar();
            if sys.scs0.fpccr() & 1 != 0
                && (heap.0..heap.1).contains(&fpcar)
                && fpcar == st.reg.sp_process() + 0x20
            {
                lazy_candidate = Some((fpcar, st.reg.s[..16].try_into().unwrap()));
            }
            if sys.scs0.fpccr() & 1 == 0
                && let Some((addr, values)) = lazy_candidate.take()
                && (0..16).all(|i| sys.bus.sram().read32(addr + i * 4) == Some(values[i as usize]))
            {
                if st.reg.exception_number == 14 {
                    out.lazy_saved = true;
                }
                if st.reg.exception_number == 15 {
                    out.lazy_saved_isr = true;
                }
            }
        }
        for byte in sys.periph.uart0.drain_tx() {
            out.events.push(byte);
            out.timed_events.push((tick, byte));
        }
        if out.done_tick.is_none() && word(&sys, marker::DONE) == DONE_VALUE {
            out.done_tick = Some(tick);
        }
        if brackets.milestones.contains(&tick) {
            let snap = snapshot(&sys, heap);
            if matches!(mode, ReplayMode::StepOne) {
                if tick == brackets.systick[1] {
                    assert!(out.physical_edges.contains(&tick));
                }
                if tick == brackets.timer0[0] {
                    assert_eq!(snap.xpsr & 0x1ff, 0);
                }
                if tick == brackets.timer0[1] {
                    assert_eq!(snap.xpsr & 0x1ff, 16);
                }
                if tick == brackets.wfi_first[0] || tick == brackets.wfi_second[0] {
                    assert!(snap.sleeping, "WFI before wake at {tick}");
                }
                if tick == brackets.wfi_first[1] || tick == brackets.wfi_second[1] {
                    assert!(!snap.sleeping, "WFI after wake at {tick}");
                }
            }
            out.milestones.push((tick, snap));
        }
    }
    out.batched = sys.batched_ticks();
    out
}

#[test]
fn freertos_step_and_batch_agree() {
    let Some(elf) = firmware() else { return };
    let brackets = discover(elf);
    let fast = replay(elf, ReplayMode::FineBatch, &brackets);
    let coarse = replay(elf, ReplayMode::CoarseBatch, &brackets);
    let slow = replay(elf, ReplayMode::StepOne, &brackets);

    assert_eq!(
        fast.timed_events, slow.timed_events,
        "UART byte completion ticks"
    );
    assert_eq!(coarse.events, slow.events, "coarse UART events");
    assert_eq!(fast.done_tick, slow.done_tick, "DONE write tick");
    assert_eq!(coarse.done_tick, slow.done_tick, "coarse DONE write tick");
    assert_eq!(slow.done_tick, Some(brackets.done));
    let transcript = String::from_utf8(slow.events.clone()).expect("ASCII UART");
    let done_rtos_tick: u32 = transcript
        .lines()
        .find_map(|line| line.strip_prefix("DONE 1 t="))
        .expect("DONE UART line")
        .parse()
        .expect("DONE RTOS tick");
    let edges_at_done = slow
        .physical_edges
        .iter()
        .filter(|&&tick| tick <= brackets.done)
        .count();
    // The printed tick is read before the DONE line is sent; an edge may occur before its marker store.
    assert!(
        (done_rtos_tick as usize..=done_rtos_tick as usize + 1).contains(&edges_at_done),
        "DONE RTOS tick must agree with physical SysTick fires"
    );
    assert_eq!(slow.milestones.len(), brackets.milestones.len());
    assert_eq!(fast.milestones, slow.milestones, "focused state snapshots");
    assert_eq!(coarse.milestones, slow.milestones, "coarse state snapshots");
    assert!(fast.slept && slow.slept);
    assert!(fast.batched > 0);
    assert!(slow.lazy_saved, "deferred FP frame preserved by PendSV");
    assert!(
        slow.lazy_saved_isr,
        "deferred FP frame preserved inside SysTick"
    );
    assert!(slow.psplim_checks > 10_000);
    assert!(slow.tick_edges.len() >= 17);
    assert_eq!(slow.physical_edges.len(), slow.tick_edges.len());
    for (i, &(_, rtos_tick)) in slow.tick_edges.iter().enumerate() {
        assert_eq!(rtos_tick, i as u32 + 1);
    }
    for pair in slow.physical_edges.windows(2) {
        let elapsed = pair[1] - pair[0];
        assert_eq!(elapsed, 150_000, "SysTick edge spacing {pair:?}");
    }
    let phase = slow.physical_edges[0] as i64 - i64::from(slow.tick_edges[0].1) * 150_000;
    assert!((0..300_000).contains(&phase));
    for (&virtual_tick, &(_, rtos_tick)) in slow.physical_edges.iter().zip(&slow.tick_edges) {
        assert_eq!(virtual_tick as i64, i64::from(rtos_tick) * 150_000 + phase);
    }
    let fp_line = transcript
        .lines()
        .find(|line| line.starts_with("FPBAD "))
        .expect("FP line");
    let fp_iters: Vec<u64> = fp_line
        .split(" ITERS ")
        .nth(1)
        .expect("ITERS")
        .split_whitespace()
        .map(|value| value.parse().expect("FP iterations"))
        .collect();
    check(
        "rp2350 freertos_e2e",
        elf,
        KNOWN_BUILDS,
        &[
            ("done", brackets.done),
            ("systick_phase", phase as u64),
            ("first_systick_edge", brackets.systick[1]),
            ("timer0_entry", brackets.timer0[1]),
            ("wfi_first_wake", brackets.wfi_first[1]),
            ("wfi_second_wake", brackets.wfi_second[1]),
            ("fp_iters_0", fp_iters[0]),
            ("fp_iters_1", fp_iters[1]),
            ("done_rtos_tick", u64::from(done_rtos_tick)),
        ],
    );
}

/// README.md states the speed of this firmware "at 10% CPU load".
/// The compiler decides how long the filter takes: GCC 16 gives 10%, GCC 13 gives 12%.
#[test]
fn speed_firmware_keeps_a_ten_percent_load() {
    let Some(elf) = mimop_testkit::firmware::build_rp2350_freertos_load(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).unwrap();
    sys.run_until_time(Tick(60_000_000));
    let log = String::from_utf8(sys.periph.uart0.drain_tx()).unwrap();
    let loads: Vec<u32> = log
        .lines()
        .filter_map(|line| {
            line.split_once(" load=")?
                .1
                .strip_suffix("/1000")?
                .parse()
                .ok()
        })
        .collect();
    assert!(loads.len() >= 3, "{log}");
    assert!(loads.iter().all(|load| (90..=130).contains(load)), "{log}");
}
