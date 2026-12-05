//! FreeRTOS ARM_CM33_NTZ integration on RP2350 virtual time.
use essiun_core::time::Tick;
use essiun_rp2350::leniency::Leniency;
use essiun_rp2350::system::Rp2350System;
use essiun_testkit::firmware::build_rp2350_freertos;
use object::{Object, ObjectSymbol};
use std::sync::OnceLock;

const MARKERS: u32 = 0x2007_0000;
const DONE_VALUE: u32 = 0x444f_4e45;
const LIMIT: u64 = 4_000_000;
// Word offsets and lengths must match struct markers in markers.h.
mod marker {
    pub const FAIL: u32 = 0;
    pub const DONE: u32 = 1;
    pub const IDLE: u32 = 2;
    pub const MILESTONES: usize = 8;
    pub const IRQ_COUNT: u32 = 4 + MILESTONES as u32;
    pub const IRQ_MASKED_VIOLATION: u32 = IRQ_COUNT + 1;
    pub const FP_BAD: u32 = IRQ_COUNT + 2;
    pub const HIGH_COUNT: u32 = IRQ_COUNT + 5;
    pub const LOW_COUNT: u32 = HIGH_COUNT + 1;
    pub const HIGH_BASEPRI: u32 = HIGH_COUNT + 2;
    pub const LOG_COUNT: u32 = HIGH_COUNT + 3;
    pub const LOG: u32 = LOG_COUNT + 1;
    pub const LOG_LEN: u32 = 8;
    pub const TICK_COUNT: u32 = LOG + LOG_LEN;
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
    while sys.current_tick.0 < LIMIT && word(&sys, marker::DONE) != DONE_VALUE {
        let next = (sys.current_tick.0 + 10_000).min(LIMIT);
        sys.run_until(Tick(next));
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
        sys.current_tick.0,
        String::from_utf8_lossy(&transcript)
    );
    sys.run_until(Tick(sys.current_tick.0 + 1_000_000));
    transcript.extend(sys.periph.uart0.drain_tx());
    assert!(!sys.is_halted(), "{}", sys.debug_summary());
    assert_eq!(word(&sys, marker::FAIL), 0);
    assert!(slept || word(&sys, marker::IDLE) > 0);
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
    assert_eq!(word(&sys, marker::LOG_COUNT), 4);
    assert_eq!(
        (0..4)
            .map(|i| word(&sys, marker::LOG + i))
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert_eq!(
        sys.leniencies(),
        [Leniency::ResetsAccessUngated, Leniency::PllInstantLock]
    );
    let actual = String::from_utf8(transcript).expect("ASCII UART");
    let expected = include_str!("firmware-freertos/expected/freertos_demo.txt");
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
}

fn snapshot(sys: &Rp2350System, heap: (u32, u32)) -> Snapshot {
    let essiun_rp2350::system::CpuCore::Arm(st) = &sys.core0 else {
        panic!("ARM core")
    };
    let r = &st.reg;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for addr in (heap.0..heap.1).step_by(4) {
        hash ^= u64::from(sys.bus.sram().read32(addr).unwrap());
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    Snapshot {
        regs: r.r,
        pc: r.pc,
        lr: r.lr,
        xpsr: r.xpsr(),
        control: r.control,
        primask: r.primask,
        basepri: r.basepri,
        faultmask: r.faultmask,
        msp: r.sp_main,
        psp: r.sp_process,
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
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Replay {
    events: Vec<(u64, u8)>,
    done_tick: Option<u64>,
    milestones: Vec<(u64, Snapshot)>,
    tick_edges: Vec<(u64, u32)>,
    physical_edges: Vec<u64>,
    slept: bool,
    batched: u64,
    lazy_saved: bool,
}

const REPLAY_END: u64 = 3_500_000;
const MILESTONES: [u64; 11] = [
    343_740, 343_741, 343_742, 421_350, 421_370, 1_321_949, 1_321_950, 1_321_951, 1_393_740,
    1_393_741, 1_393_742,
];

fn heap_range(elf: &[u8]) -> (u32, u32) {
    let obj = object::File::parse(elf).unwrap();
    let symbol = obj
        .symbols()
        .find(|s| s.name() == Ok("ucHeap"))
        .expect("ucHeap symbol");
    let start = symbol.address() as u32;
    (start, start + symbol.size() as u32)
}

fn replay(elf: &[u8], batched: bool) -> Replay {
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).expect("load FreeRTOS ELF");
    let heap = heap_range(elf);
    let mut out = Replay {
        events: Vec::new(),
        done_tick: None,
        milestones: Vec::new(),
        tick_edges: Vec::new(),
        physical_edges: Vec::new(),
        slept: false,
        batched: 0,
        lazy_saved: false,
    };
    let mut lazy_candidate: Option<(u32, [u32; 16])> = None;
    while sys.current_tick.0 < REPLAY_END {
        let now = sys.current_tick.0;
        let next_systick = sys.scs0.systick.next_fire();
        let milestone = MILESTONES
            .iter()
            .copied()
            .find(|&t| t > now)
            .unwrap_or(REPLAY_END);
        if batched {
            let due = sys.periph.uart0.next_tx_due(now).unwrap_or(now + 5_000);
            let stride = if now >= 3_200_000 && out.done_tick.is_none() {
                1
            } else {
                5_000
            };
            let target = (now + stride)
                .min(due.max(now + 1))
                .min(milestone)
                .min(REPLAY_END);
            sys.run_until(Tick(target));
        } else {
            sys.step_one();
        }
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
        let tick = sys.current_tick.0;
        if !batched && tick == next_systick {
            out.physical_edges.push(tick);
        }
        out.slept |= sys.is_wfi_sleeping(0);
        if !batched {
            let count = word(&sys, marker::TICK_COUNT) as usize;
            if count > out.tick_edges.len() {
                assert_eq!(count, out.tick_edges.len() + 1);
                out.tick_edges
                    .push((tick, word(&sys, marker::TICK_EDGES + count as u32 - 1)));
            }
            let essiun_rp2350::system::CpuCore::Arm(st) = &sys.core0 else {
                unreachable!()
            };
            let fpcar = sys.scs0.fpcar();
            if sys.scs0.fpccr() & 1 != 0
                && (heap.0..heap.1).contains(&fpcar)
                && fpcar == st.reg.sp_process + 0x20
            {
                lazy_candidate = Some((fpcar, st.reg.s[..16].try_into().unwrap()));
            }
            if sys.scs0.fpccr() & 1 == 0
                && let Some((addr, values)) = lazy_candidate.take()
                && st.reg.exception_number == 14
                && (0..16).all(|i| sys.bus.sram().read32(addr + i * 4) == Some(values[i as usize]))
            {
                out.lazy_saved = true;
            }
        }
        out.events.extend(
            sys.periph
                .uart0
                .drain_tx()
                .into_iter()
                .map(|byte| (tick, byte)),
        );
        if out.done_tick.is_none() && word(&sys, marker::DONE) == DONE_VALUE {
            out.done_tick = Some(tick);
        }
        if MILESTONES.contains(&tick) {
            out.milestones.push((tick, snapshot(&sys, heap)));
        }
    }
    out.batched = sys.batched_ticks();
    out
}

#[test]
fn freertos_step_and_batch_agree() {
    let Some(elf) = firmware() else { return };
    let fast = replay(elf, true);
    let slow = replay(elf, false);
    assert_eq!(fast.events, slow.events, "UART byte completion ticks");
    assert_eq!(fast.done_tick, slow.done_tick, "DONE write tick");
    assert!((3_300_000..3_500_000).contains(&slow.done_tick.unwrap()));
    assert_eq!(slow.milestones.len(), MILESTONES.len());
    assert_eq!(fast.milestones, slow.milestones, "focused state snapshots");
    assert!(fast.slept && slow.slept);
    assert!(fast.batched > 0);
    assert!(slow.lazy_saved, "deferred FP frame preserved by PendSV");
    assert!(slow.tick_edges.len() >= 17);
    assert_eq!(slow.physical_edges.len(), slow.tick_edges.len());
    for (i, &(_, rtos_tick)) in slow.tick_edges.iter().enumerate() {
        assert_eq!(rtos_tick, i as u32 + 1);
    }
    for pair in slow.physical_edges.windows(2) {
        let elapsed = pair[1] - pair[0];
        assert!(
            elapsed.abs_diff(150_000) <= 1,
            "SysTick edge spacing {pair:?}"
        );
    }
    let phase = 193_741i64;
    assert_eq!(
        slow.physical_edges[0] as i64 - i64::from(slow.tick_edges[0].1) * 150_000,
        phase
    );
    for (&virtual_tick, &(_, rtos_tick)) in slow.physical_edges.iter().zip(&slow.tick_edges) {
        assert!((virtual_tick as i64 - (i64::from(rtos_tick) * 150_000 + phase)).abs() <= 1);
        assert!(virtual_tick / 150_000 <= u64::from(rtos_tick) + 2);
    }
}
