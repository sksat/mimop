use common::*;
use mimop_core::{
    assert_dsl::MemWidth,
    board::Board as BoardTrait,
    board_io::{BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};
use mimop_stm32h743::sleep::PowerState;
mod common;

const COUNT: u64 = 0x2400_0040;
const PWR_CPUCR_STOPF: u32 = 1 << 5;
const EXTI15_10: u16 = 16 + 40;
const LD1: u64 = 1 << 16;

fn count(b: &Board) -> u64 {
    b.read_memory(COUNT, MemWidth::U32).unwrap()
}

/// Press B1 at `press` and step until the handler has counted `n` wakes.
/// Returns (handler-entry tick, LD1 edge tick).
fn press_and_wake(b: &mut Board, press: u64, n: u64) -> (u64, u64) {
    b.run_until(Tick(press));
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
    assert_eq!(b.snapshot().power, PowerState::Stop);
    b.set_button("B1", true).unwrap();
    let led = b.gpio_pad_levels().unwrap() & LD1;
    let (mut entry, mut edge) = (None, None);
    while edge.is_none() || count(b) < n {
        assert!(b.step_one(), "{:?}", b.halt_reason());
        let tick = b.current_tick().0;
        if entry.is_none() && b.soc().cpu().exception_number == EXTI15_10 {
            entry = Some(tick);
        }
        if edge.is_none() && b.gpio_pad_levels().unwrap() & LD1 != led {
            edge = Some(tick);
        }
        assert!(tick < press + 100, "no wake by {tick}");
    }
    (entry.unwrap(), edge.unwrap())
}

#[test]
fn firmware_stop_wakes_twice_with_exact_ticks() {
    let Some(mut b) = boot("stop_wake") else {
        return;
    };
    assert_eq!(press_and_wake(&mut b, 1000, 1), (1001, 1008));
    assert_ne!(b.snapshot().pwr[4] & PWR_CPUCR_STOPF, 0);
    // STOPWUCK = 0: the wake clock is HSI, which is also the reset clock.
    assert_eq!(b.sys_clk_hz(), 64_000_000);
    b.run_until(Tick(1500));
    assert_eq!(b.snapshot().power, PowerState::Stop);
    b.set_button("B1", false).unwrap();
    assert_eq!(press_and_wake(&mut b, 2000, 2), (2001, 2008));
    assert_eq!(b.gpio_pad_levels().unwrap() & LD1, 0);
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
}

#[test]
fn firmware_stop_wake_matches_step_one_and_run_until() {
    let Some(elf) =
        mimop_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "stop_wake")
    else {
        return;
    };
    // One ELF for both runs: each build embeds its own temporary paths.
    let load = || {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        b
    };
    let (mut stepped, mut batched) = (load(), load());
    // (tick, B1 level) schedule applied identically to both runs.
    let schedule = [(1000, true), (1500, false), (2000, true), (2600, false)];
    let mut next = 0;
    while stepped.current_tick().0 < 3000 {
        if next < schedule.len() && stepped.current_tick().0 == schedule[next].0 {
            stepped.set_button("B1", schedule[next].1).unwrap();
            next += 1;
        }
        assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
    }
    for (tick, level) in schedule {
        batched.run_until(Tick(tick));
        batched.set_button("B1", level).unwrap();
    }
    batched.run_until(Tick(3000));
    assert_eq!(count(&stepped), 2);
    assert_eq!(stepped.save_state().unwrap(), batched.save_state().unwrap());
}

use mimop_core::board::BoardDebug as _;
